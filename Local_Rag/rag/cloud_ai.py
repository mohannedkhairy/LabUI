"""The owner's own AI provider accounts: chat, embeddings and reranking.

Active when LABUI_AI=cloud (the hosted WebUI). Nothing runs on this machine.
Each role (chat, background, embedding, rerank) names a provider and a model.
Keys are kept in an owner-only file or in environment variables. They are sent
only to the provider they belong to and are never returned to the browser.

Existing call sites speak the Ollama chat format, so `post_chat` accepts that
payload and returns a response object of the same shape.
"""
from __future__ import annotations

import json
import os
import re
import tempfile
import threading
from urllib.parse import urlsplit

import numpy as np
import requests

import ai_usage
from config import DATA_DIR, EMBED_DIM, EMBED_QUERY_INSTRUCTION
from retrieval.remote import RemoteEncoder, RemoteModelError

ENABLED = os.environ.get("LABUI_AI") == "cloud"
SETTINGS_PATH = DATA_DIR / "ai-settings.json"
ROLES = ("chat", "background", "embedding", "rerank")

# Suggestions only: any model ID the account can use may be typed in Settings.
PROVIDERS = {
    "openrouter": {
        "label": "OpenRouter", "env": "OPENROUTER_API_KEY",
        "base_url": "https://openrouter.ai/api/v1", "keys_url": "https://openrouter.ai/settings/keys",
        "about": "One key for models from many companies, including embeddings and reranking.",
        "chat": ["anthropic/claude-opus-5.6", "anthropic/claude-sonnet-5.6", "openai/gpt-6.2-sol",
                 "google/gemini-4-neon", "qwen/qwen4-max", "deepseek/deepseek-v4.1-flash"],
        "embedding": ["openai/text-embedding-3-large", "openai/text-embedding-3-small",
                      "qwen/qwen3-embedding-8b", "baai/bge-m3"],
        "rerank": ["cohere/rerank-5-fast", "cohere/rerank-5-pro", "qwen/qwen3-reranker-8b"],
    },
    "alibaba": {
        "label": "Alibaba Model Studio", "env": "DASHSCOPE_API_KEY",
        "base_url": "https://dashscope-intl.aliyuncs.com/compatible-mode/v1",
        "keys_url": "https://modelstudio.console.alibabacloud.com/",
        "about": "Qwen models, with embeddings and reranking. A key works only in its own region.",
        "endpoints": {
            "Singapore": "https://dashscope-intl.aliyuncs.com/compatible-mode/v1",
            "China (Beijing)": "https://dashscope.aliyuncs.com/compatible-mode/v1",
            "China (Hong Kong)": "https://cn-hongkong.dashscope.aliyuncs.com/compatible-mode/v1",
            "US (Virginia)": "https://dashscope-us.aliyuncs.com/compatible-mode/v1",
        },
        "chat": ["qwen4-max", "qwen3.7-plus", "qwen3.8-flash"],
        "embedding": ["text-embedding-v4", "qwen3.7-text-embedding"],
        "rerank": ["qwen3-rerank"],
    },
    "openai": {
        "label": "OpenAI", "env": "OPENAI_API_KEY",
        "base_url": "https://api.openai.com/v1", "keys_url": "https://platform.openai.com/api-keys",
        "about": "GPT models and embeddings. OpenAI has no reranking models.",
        "chat": ["gpt-6.2-sol", "gpt-6.3-astra", "gpt-6.1-terra", "gpt-6-luna"],
        "embedding": ["text-embedding-3-large", "text-embedding-3-small"],
        "rerank": [],
    },
    "anthropic": {
        "label": "Anthropic", "env": "ANTHROPIC_API_KEY",
        "base_url": "https://api.anthropic.com", "keys_url": "https://platform.claude.com/settings/keys",
        "about": "Claude models for chat and writing. Anthropic has no embedding or reranking models, "
                 "so add another provider for meaning-based paper search.",
        "chat": ["claude-opus-5-6", "claude-sonnet-5-6", "claude-haiku-5-5"],
        "embedding": [], "rerank": [],
    },
    "custom": {
        "label": "Other (OpenAI-compatible)", "env": "", "base_url": "", "keys_url": "",
        "about": "Any other service with an OpenAI-compatible API. Enter its HTTPS base URL.",
        "chat": [], "embedding": [], "rerank": [],
    },
}
CAPABILITY = {"chat": "chat", "background": "chat", "embedding": "embedding", "rerank": "rerank"}
# These embedding families are trained so that a prefix of the vector is valid.
_SHORTENABLE = re.compile(r"text-embedding-3|text-embedding-v[34]|qwen3[^/]*-(?:text-)?embedding|gemini-embedding", re.I)
# Current Claude models that take the effort setting and server-side refusal fallback.
_CLAUDE_CURRENT = re.compile(r"^claude-(?:fable-5|opus-5|sonnet-5-[56])")
_lock = threading.RLock()
_http = requests.Session()


class CloudAIError(requests.RequestException, RemoteModelError):
    """A message that is safe to show: it never holds a key or provider response body."""

    def __init__(self, message, status=None):
        super().__init__(message)
        self.status = status


# ── Settings ─────────────────────────────────────────────────────────────────
def _read():
    try:
        value = json.loads(SETTINGS_PATH.read_text(encoding="utf-8"))
    except FileNotFoundError:
        value = {}
    except (OSError, ValueError) as exc:
        raise CloudAIError("The saved AI settings could not be read.") from exc
    value.setdefault("providers", {})
    value.setdefault("roles", {})
    value.setdefault("automatic", True)
    return value


def _write(value):
    SETTINGS_PATH.parent.mkdir(parents=True, exist_ok=True)
    # mkstemp creates the file with owner-only permissions.
    handle, name = tempfile.mkstemp(dir=SETTINGS_PATH.parent, prefix=".ai-settings-")
    try:
        with os.fdopen(handle, "w", encoding="utf-8") as file:
            json.dump(value, file, indent=2)
        os.replace(name, SETTINGS_PATH)
    except BaseException:
        if os.path.exists(name):
            os.unlink(name)
        raise


def _connection(settings, provider):
    """Return (base URL, key, where the key came from)."""
    saved = settings["providers"].get(provider, {})
    base = saved.get("base_url") or PROVIDERS[provider]["base_url"]
    if saved.get("api_key"):
        return base, saved["api_key"], "saved"
    env = PROVIDERS[provider]["env"]
    key = os.environ.get(env, "").strip() if env else ""
    return base, key, "environment" if key else ""


def _role(settings, name):
    """The saved choice, or a recommended model from the first connected provider."""
    if name in settings["roles"]:
        choice = settings["roles"][name]
        if name != "background" or choice.get("provider"):
            return {"provider": choice.get("provider", ""), "model": choice.get("model", "")}
        name = "chat"  # "Same as chat"
        return _role(settings, name)
    if name == "background":
        return _role(settings, "chat")
    for provider, info in PROVIDERS.items():
        if info[CAPABILITY[name]] and _connection(settings, provider)[1]:
            return {"provider": provider, "model": info[CAPABILITY[name]][0]}
    return {"provider": "", "model": ""}


def _ready(settings, name):
    choice = _role(settings, name)
    return bool(choice["provider"] and choice["model"] and _connection(settings, choice["provider"])[1])


def role(name):
    return _role(_read(), name)


def ready(name):
    try:
        return _ready(_read(), name)
    except CloudAIError:
        return False


def automatic():
    return bool(_read()["automatic"])


def pin():
    """Save recommended choices, so adding another key later cannot change them."""
    with _lock:
        settings = _read()
        changed = False
        for name in ("chat", "embedding", "rerank"):
            choice = _role(settings, name)
            if name not in settings["roles"] and choice["provider"]:
                settings["roles"][name] = choice
                changed = True
        if changed:
            _write(settings)


def public():
    settings = _read()
    return {
        "providers": [{
            "id": name, "label": info["label"], "about": info["about"], "keys_url": info["keys_url"],
            "key_source": _connection(settings, name)[2], "environment_variable": info["env"],
            "base_url": _connection(settings, name)[0], "endpoints": info.get("endpoints", {}),
            "base_url_editable": name in ("alibaba", "custom"),
            "suggestions": {kind: info[kind] for kind in ("chat", "embedding", "rerank")},
            "supports": [kind for kind in ("chat", "embedding", "rerank") if info[kind] or name == "custom"],
        } for name, info in PROVIDERS.items()],
        "roles": {name: settings["roles"].get(name) if name == "background" and name in settings["roles"]
                  else {"provider": "", "model": ""} if name == "background" else _role(settings, name)
                  for name in ROLES},
        "ready": {name: _ready(settings, name) for name in ROLES},
        "automatic": settings["automatic"],
    }


def _clean_base_url(value):
    value = value.strip().rstrip("/")
    try:
        url = urlsplit(value)
        port = url.port
    except ValueError:
        raise ValueError("Enter a valid API base URL.") from None
    if (url.scheme != "https" or not url.hostname or "@" in url.netloc or url.query or url.fragment
            or port not in (None, 443)):
        raise ValueError("The base URL must start with https:// and contain no sign-in, query or port.")
    if value.endswith(("/chat/completions", "/embeddings", "/models", "/messages")):
        raise ValueError("Enter the base URL, such as https://api.example.com/v1, without the request path.")
    return value


def save_provider(provider, api_key="", base_url="", clear=False):
    if provider not in PROVIDERS:
        raise ValueError("Unknown AI provider.")
    api_key = api_key.strip()
    if api_key and (len(api_key) > 4096 or not re.fullmatch(r"[\x21-\x7e]+", api_key)):
        raise ValueError("An API key has no spaces or special characters. Copy it again.")
    with _lock:
        settings = _read()
        saved = dict(settings["providers"].get(provider, {}))
        old_base, _, source = _connection(settings, provider)
        if clear:
            saved.pop("api_key", None)
        elif provider in ("alibaba", "custom"):
            base = _clean_base_url(base_url or old_base)
            if base != old_base and source and not api_key:
                raise ValueError("Enter the API key again when you change the address. "
                                 "A saved key is never sent to a different address.")
            if provider == "alibaba" and not urlsplit(base).hostname.endswith(".aliyuncs.com"):
                raise ValueError("Alibaba addresses end in aliyuncs.com. Use Other for a different service.")
            saved["base_url"] = base
        if api_key and not clear:
            saved["api_key"] = api_key
        if not clear and not api_key and not source:
            raise ValueError("Enter an API key.")
        settings["providers"][provider] = saved
        _write(settings)


def save_roles(roles, automatic_work):
    with _lock:
        settings = _read()
        for name in ROLES:
            if name not in roles:
                continue
            provider = str(roles[name].get("provider") or "").strip()
            model = str(roles[name].get("model") or "").strip()
            if not provider:
                available = name == "background" or any(
                    info[CAPABILITY[name]] and _connection(settings, other)[1] for other, info in PROVIDERS.items())
                if available:
                    settings["roles"][name] = {"provider": "", "model": ""}
                else:
                    settings["roles"].pop(name, None)  # Nothing to turn off yet: a later key may fill it.
                continue
            if provider not in PROVIDERS:
                raise ValueError("Unknown AI provider.")
            info = PROVIDERS[provider]
            if not info[CAPABILITY[name]] and provider != "custom":
                raise ValueError(f"{info['label']} has no {CAPABILITY[name]} models.")
            if not model or len(model) > 200 or not re.fullmatch(r"[\x21-\x7e]+", model):
                raise ValueError(f"Choose a model for {name}.")
            if not _connection(settings, provider)[1]:
                raise ValueError(f"Add an API key for {info['label']} first.")
            settings["roles"][name] = {"provider": provider, "model": model}
        settings["automatic"] = bool(automatic_work)
        _write(settings)


# ── Requests ─────────────────────────────────────────────────────────────────
def _error(provider, status):
    label = PROVIDERS[provider]["label"]
    if status in (401, 403):
        text = f"{label} did not accept the API key, or the key cannot use this model. Check it in Settings."
    elif status == 402:
        text = f"{label} reports that the account has no credit left."
    elif status == 404:
        text = f"{label} does not offer this model to your account. Choose another model in Settings."
    elif status == 429:
        text = f"{label} is limiting requests, or the account has reached its quota. Try again later."
    elif status == 400:
        text = f"{label} did not accept the request. The model may not support this task."
    elif status and status >= 500:
        text = f"{label} is temporarily unavailable. Try again later."
    else:
        text = f"{label} could not be reached. Try again later."
    return CloudAIError(text, status)


def _target(name, model=None):
    settings = _read()
    choice = _role(settings, name)
    if not choice["provider"] or not choice["model"]:
        raise CloudAIError("No AI model is set up. Add an AI provider in Settings.")
    base, key, _ = _connection(settings, choice["provider"])
    if not key:
        raise CloudAIError(f"Add an API key for {PROVIDERS[choice['provider']]['label']} in Settings.")
    return choice["provider"], base, key, model or choice["model"]


def _send(provider, method, url, key, *, body=None, stream=False, timeout=(10, 300)):
    headers = {"Authorization": "Bearer " + key}
    if provider == "openrouter":
        headers["X-Title"] = "LabUI"
    try:
        # A redirect could carry the key to another address.
        response = _http.request(method, url, json=body, headers=headers, stream=stream,
                                 timeout=timeout, allow_redirects=False)
    except requests.RequestException:
        raise _error(provider, None) from None
    if response.status_code != 200:
        status = response.status_code
        response.close()
        raise _error(provider, status)
    return response


def _json(provider, response):
    try:
        value = response.json()
    except ValueError:
        value = None
    if not isinstance(value, dict) or value.get("error"):
        error = value.get("error") if isinstance(value, dict) else None
        code = error.get("code") if isinstance(error, dict) else None
        raise _error(provider, code if isinstance(code, int) else 502)
    return value


def _image_type(data):
    if data.startswith("iVBOR"):
        return "image/png"
    if data.startswith("R0lGOD"):
        return "image/gif"
    if data.startswith("UklGR"):
        return "image/webp"
    return "image/jpeg"


def _plain_image(value):
    """Uploads arrive as base64, sometimes as a full data URL."""
    return value.split(",", 1)[1] if value.startswith("data:") else value


def _compatible_messages(messages):
    out = []
    for message in messages:
        content = message["content"]
        if message.get("images"):
            content = [{"type": "text", "text": content}]
            for image in map(_plain_image, message["images"]):
                content.append({"type": "image_url",
                                "image_url": {"url": f"data:{_image_type(image)};base64,{image}"}})
        out.append({"role": message["role"], "content": content})
    return out


def _compatible_chat(target, payload, name="background"):
    """Yield text, then ('done', reason), from an OpenAI-compatible service."""
    provider, base, key, model = target
    messages = _compatible_messages(payload["messages"])
    body = {"model": model, "messages": messages, "stream": True}
    if provider != "custom":  # Other services may reject the option.
        body["stream_options"] = {"include_usage": True}
    # Reasoning uses the same allowance as the answer, so the small limits
    # chosen for local models would cut answers short.
    if provider == "openai":
        body["max_completion_tokens"] = 32000
    elif provider == "openrouter":
        body["max_tokens"] = 16000
    schema = payload.get("format")
    if schema:
        if isinstance(schema, dict):
            text = "\nReturn only JSON that matches this schema:\n" + json.dumps(schema)
            system = next((m for m in messages if m["role"] == "system"), None)
            if system:
                system["content"] += text
            else:
                messages.insert(0, {"role": "system", "content": text.strip()})
        if isinstance(schema, dict) and provider in ("openai", "openrouter"):
            body["response_format"] = {"type": "json_schema",
                                       "json_schema": {"name": "result", "schema": schema}}
        else:
            body["response_format"] = {"type": "json_object"}
        if provider == "alibaba":
            body["enable_thinking"] = False  # Qwen refuses JSON output while thinking.
    try:
        response = _send(provider, "POST", base + "/chat/completions", key, body=body, stream=True)
    except CloudAIError as exc:
        if exc.status != 400 or not schema:
            raise
        # The schema is also in the prompt, so a model without JSON mode can still answer.
        body.pop("response_format")
        body.pop("enable_thinking", None)
        response = _send(provider, "POST", base + "/chat/completions", key, body=body, stream=True)
    reason, used = None, {}
    with response:
        try:
            for raw in response.iter_lines():
                line = raw.decode("utf-8", "replace")
                if not line.startswith("data:"):
                    continue
                data = line[5:].strip()
                if data == "[DONE]":
                    break
                event = json.loads(data)
                if event.get("error"):
                    code = event["error"].get("code") if isinstance(event["error"], dict) else None
                    raise _error(provider, code if isinstance(code, int) else 502)
                used = event.get("usage") or used
                for choice in (event.get("choices") or [])[:1]:
                    text = (choice.get("delta") or {}).get("content")
                    if text:
                        yield text
                    reason = choice.get("finish_reason") or reason
        except CloudAIError:
            raise
        except (requests.RequestException, ValueError, AttributeError, TypeError):
            raise CloudAIError(f"The answer from {PROVIDERS[provider]['label']} was interrupted.") from None
    ai_usage.record(provider, model, name, used.get("prompt_tokens"), used.get("completion_tokens"), used.get("cost"))
    if reason is None:
        raise CloudAIError(f"The answer from {PROVIDERS[provider]['label']} was interrupted.")
    if reason == "content_filter":
        raise CloudAIError("The provider declined to answer this request.")
    yield ("done", "length" if reason == "length" else "stop")


def _anthropic_client(base, key, timeout=300.0):
    from anthropic import Anthropic
    return Anthropic(api_key=key, base_url=base, timeout=timeout)


def _anthropic_failure(exc):
    import anthropic
    if isinstance(exc, anthropic.APIStatusError):
        return _error("anthropic", exc.status_code)
    return _error("anthropic", None)


def _anthropic_chat(target, payload, name):
    import anthropic
    provider, base, key, model = target
    system = "\n\n".join(m["content"] for m in payload["messages"] if m["role"] == "system")
    messages = []
    for message in payload["messages"]:
        if message["role"] == "system":
            continue
        content = [{"type": "image", "source": {"type": "base64", "media_type": _image_type(image), "data": image}}
                   for image in map(_plain_image, message.get("images") or [])]
        content.append({"type": "text", "text": message["content"]})
        messages.append({"role": message["role"], "content": content})
    options = {"model": model, "max_tokens": 32000, "messages": messages}
    if system:
        options["system"] = system
    if _CLAUDE_CURRENT.match(model):
        options["output_config"] = {"effort": "low" if name == "background" else "medium"}
        # If a safety check declines a request, Anthropic retries it on another Claude model.
        options.update(betas=["server-side-fallback-2026-07-01"], fallbacks="default")
    schema = payload.get("format")
    if isinstance(schema, dict):
        options.setdefault("output_config", {})["format"] = {
            "type": "json_schema", "schema": anthropic.transform_schema(schema)}
    try:
        with _anthropic_client(base, key).beta.messages.stream(**options) as stream:
            yield from stream.text_stream
            final = stream.get_final_message()
    except anthropic.APIError as exc:
        raise _anthropic_failure(exc) from None
    except ValueError:
        raise CloudAIError("The answer from Anthropic was interrupted.") from None
    used = final.usage
    ai_usage.record(provider, model, name, used.input_tokens + (used.cache_read_input_tokens or 0) +
                    (used.cache_creation_input_tokens or 0), used.output_tokens)
    if final.stop_reason == "refusal":
        raise CloudAIError("The provider declined to answer this request.")
    if final.stop_reason == "schema_enforcement_failed":
        raise CloudAIError("The model did not return the requested format. Try again.")
    yield ("done", "length" if final.stop_reason == "max_tokens" else "stop")


class _ChatResponse:
    """The part of requests.Response that the Ollama call sites use."""
    status_code = 200

    def __init__(self, events, model):
        self._events, self._model = events, model

    def __enter__(self):
        return self

    def __exit__(self, *_):
        self._events.close()

    def raise_for_status(self):
        pass

    def iter_lines(self):
        for event in self._events:
            if isinstance(event, tuple):
                yield json.dumps({"model": self._model, "done": True, "done_reason": event[1]}).encode()
            else:
                yield json.dumps({"model": self._model, "message": {"role": "assistant", "content": event},
                                  "done": False}).encode()

    def json(self):
        text, reason = [], "stop"
        for event in self._events:
            if isinstance(event, tuple):
                reason = event[1]
            else:
                text.append(event)
        return {"model": self._model, "message": {"role": "assistant", "content": "".join(text)},
                "done": True, "done_reason": reason}


def post_chat(base_url, payload, *, stream=False, timeout=300, role="background"):
    """Send an Ollama-format chat request to the provider chosen for this role."""
    if not ENABLED:
        kwargs = {"stream": True} if stream else {}
        return requests.post(base_url.rstrip("/") + "/api/chat", json=payload, timeout=timeout, **kwargs)
    target = _target(role, payload.get("model") if role == "chat" else None)
    chat = _anthropic_chat(target, payload, role) if target[0] == "anthropic" else _compatible_chat(target, payload, role)
    return _ChatResponse(chat, target[3])


def chat_models():
    """The chosen chat model first, then the other suggestions from that provider."""
    choice = role("chat")
    if not ready("chat"):
        return []
    return list(dict.fromkeys([choice["model"], *PROVIDERS[choice["provider"]]["chat"]]))


def provider_label(name="chat"):
    provider = role(name)["provider"]
    if provider == "custom":
        return "Custom provider"
    return PROVIDERS[provider]["label"] if provider else "AI provider"


# ── Embeddings and reranking ─────────────────────────────────────────────────
class CloudEncoder(RemoteEncoder):
    """Vectors from the embedding role, always at the index's own dimensions."""
    device = "cloud"

    def __init__(self, target=None):
        self.provider, base, self.key, model = target or _target("embedding")
        instruct = EMBED_QUERY_INSTRUCTION if re.search(r"qwen3-embedding", model, re.I) else ""
        # Alibaba accepts 10 texts and 8,192 tokens in one request.
        super().__init__(base, model, EMBED_DIM, instruct, batch_size=6 if self.provider == "alibaba" else 32)
        self.shorten = bool(_SHORTENABLE.search(model))

    def request(self, path, payload, timeout=None):
        body = {"model": self.model, **payload}
        if self.shorten:
            body["dimensions"] = self.dimensions
        timeout = timeout or (10, 120)
        try:
            response = _send(self.provider, "POST", self.base_url + path, self.key, body=body, timeout=timeout)
        except CloudAIError as exc:
            if exc.status != 400 or not self.shorten:
                raise
            body.pop("dimensions")
            response = _send(self.provider, "POST", self.base_url + path, self.key, body=body, timeout=timeout)
        value = _json(self.provider, response)
        used = value.get("usage") or {}
        ai_usage.record(self.provider, self.model, "embedding", used.get("prompt_tokens") or used.get("total_tokens"),
                        cost=used.get("cost"))
        for item in value.get("data") or []:
            vector = item.get("embedding") if isinstance(item, dict) else None
            if not isinstance(vector, list) or len(vector) == self.dimensions:
                continue
            if self.shorten and len(vector) > self.dimensions:
                item["embedding"] = vector[:self.dimensions]
            else:
                raise CloudAIError(f"{self.model} returns {len(vector)} dimensions, but LabUI stores "
                                   f"{self.dimensions}. Choose another embedding model in Settings.")
        return value

    def encode_query(self, query):
        if self.instruction:
            return super().encode_query(query)
        return self.encode([query], interactive=True)[0]


class CloudReranker:
    device = "cloud"

    def __init__(self, target=None):
        self.provider, self.base_url, self.key, self.model = target or _target("rerank")

    def predict(self, pairs, **_):
        pairs = list(pairs)
        if not pairs:
            return np.empty(0, dtype=np.float32)
        if self.provider == "alibaba":
            url = self.base_url.replace("/compatible-mode/", "/compatible-api/") + "/reranks"
        else:
            url = self.base_url + "/rerank"
        value = _json(self.provider, _send(self.provider, "POST", url, self.key, timeout=(5, 30), body={
            "model": self.model, "query": pairs[0][0], "documents": [text for _, text in pairs],
            "top_n": len(pairs)}))
        used = value.get("usage") or {}
        ai_usage.record(self.provider, self.model, "rerank", used.get("total_tokens"), cost=used.get("cost"))
        scores = np.full(len(pairs), -np.inf, dtype=np.float32)
        try:
            for item in value["results"]:
                scores[item["index"]] = float(item["relevance_score"])
        except (KeyError, TypeError, IndexError, ValueError):
            raise CloudAIError("The reranking model returned an unusable result.") from None
        return scores


def check_embedding(provider, model):
    """Embed one question with a model that is not saved yet."""
    if provider not in PROVIDERS:
        raise ValueError("Unknown AI provider.")
    base, key, _ = _connection(_read(), provider)
    if not key or not model:
        raise ValueError("Choose a connected provider and a model for paper search.")
    CloudEncoder((provider, base, key, model)).encode_query("Which gas was used?")


def encoder():
    return CloudEncoder() if ready("embedding") else None


def reranker():
    return CloudReranker() if ready("rerank") else None


def embedding_profile():
    """Identify the vector space, so vectors from two models are never mixed."""
    choice = role("embedding")
    if not choice["provider"]:
        return None
    instruct = EMBED_QUERY_INSTRUCTION if re.search(r"qwen3-embedding", choice["model"], re.I) else ""
    return {"provider": "cloud:" + choice["provider"], "model": choice["model"], "query_instruction": instruct}


# ── Model lists and tests for the Settings page ──────────────────────────────
def list_models(provider, kind):
    if provider not in PROVIDERS or kind not in ("chat", "embedding", "rerank"):
        raise ValueError("Unknown AI provider or model type.")
    settings = _read()
    base, key, _ = _connection(settings, provider)
    if not key:
        raise CloudAIError(f"Add an API key for {PROVIDERS[provider]['label']} first.")
    if provider == "anthropic":
        import anthropic
        if kind != "chat":
            return []
        try:
            return [model.id for model in _anthropic_client(base, key, 30.0).models.list(limit=100)]
        except anthropic.APIError as exc:
            raise _anthropic_failure(exc) from None
    path = "/models"
    if provider == "openrouter":
        path = {"chat": "/models", "embedding": "/embeddings/models",
                "rerank": "/models?output_modalities=rerank"}[kind]
    value = _json(provider, _send(provider, "GET", base + path, key, timeout=(10, 30)))
    names = sorted({m["id"] for m in value.get("data") or [] if isinstance(m, dict) and isinstance(m.get("id"), str)})
    if provider == "openrouter":
        return names
    patterns = {"embedding": r"embed", "rerank": r"rerank"}
    if kind in patterns:
        found = [name for name in names if re.search(patterns[kind], name, re.I)]
        return found or PROVIDERS[provider][kind]
    return [name for name in names if not re.search(
        r"embed|rerank|tts|whisper|audio|realtime|transcribe|image|moderation|sora|dall-e|asr|wan\d|video|davinci|babbage",
        name, re.I)]


def test_role(name):
    """One very small real request, so the key and model are both proven."""
    if name not in ROLES:
        raise ValueError("Unknown AI task.")
    target = _target(name)
    if name in ("chat", "background"):
        answer = post_chat("", {"model": target[3], "messages": [{"role": "user", "content": "Reply with the word ready."}]},
                           role=name).json()["message"]["content"]
        if not answer.strip():
            raise CloudAIError("The model returned an empty answer.")
    elif name == "embedding":
        CloudEncoder(target).encode_query("Which gas was used?")
    else:
        scores = CloudReranker(target).predict([
            ("Which gas was used?", "The experiment used nitrogen gas."),
            ("Which gas was used?", "The recipe contains flour and butter.")])
        if not scores[0] > scores[1]:
            raise CloudAIError("The reranking model did not rank the relevant text first.")
    return f"{target[3]} is working."
