"""Provider accounts, against a local stand-in. No real provider is contacted."""
import json
import os
import stat
import sys
import tempfile
import threading
import unittest
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[1]
sys.path[:0] = [str(ROOT / "submission_strategy"), str(ROOT / "Local_Rag" / "rag")]
import cloud_ai  # noqa: E402

SECRET = "sk-test-secret"


class Provider(BaseHTTPRequestHandler):
    calls = []
    script = []  # (status, text) answers used before the defaults

    def log_message(self, *_):
        pass

    def reply(self, body, status=200, kind="application/json"):
        body = body if isinstance(body, bytes) else json.dumps(body).encode()
        self.send_response(status)
        self.send_header("Content-Type", kind)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def do_GET(self):
        Provider.calls.append((self.path, None, dict(self.headers)))
        self.reply({"data": [{"id": "gpt-a"}, {"id": "text-embedding-3-small"}, {"id": "whisper-1"}]})

    def do_POST(self):
        body = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        Provider.calls.append((self.path, body, {k.lower(): v for k, v in self.headers.items()}))
        if Provider.script:
            status, text = Provider.script.pop(0)
            return self.reply(text.encode(), status, "text/event-stream" if status == 200 else "application/json")
        if self.path.startswith("/v1/messages"):
            return self.reply(claude("Hello from Claude", "end_turn"), kind="text/event-stream")
        if self.path.endswith("/embeddings"):
            size = body.get("dimensions", 1536)
            return self.reply({"model": "renamed", "data": [
                {"index": i, "embedding": [1.0] + [0.0] * (size - 1)} for i in reversed(range(len(body["input"])))]})
        if self.path.endswith(("/rerank", "/reranks")):
            return self.reply({"results": [{"index": 1, "relevance_score": .9}, {"index": 0, "relevance_score": .2}]})
        self.reply(sse("Hel", "lo"), kind="text/event-stream")


def sse(*texts, reason="stop"):
    events = [{"choices": [{"delta": {"content": text}}]} for text in texts]
    if reason:
        events.append({"choices": [{"delta": {}, "finish_reason": reason}]})
    return "".join(f"data: {json.dumps(event)}\n\n" for event in events).encode() + b"data: [DONE]\n\n"


def claude(text, reason):
    usage = {"input_tokens": 1, "output_tokens": 1}
    events = [
        ("message_start", {"message": {"id": "m", "type": "message", "role": "assistant", "model": "x", "content": [],
                                       "stop_reason": None, "stop_sequence": None, "usage": usage}}),
        ("content_block_start", {"index": 0, "content_block": {"type": "text", "text": ""}}),
        ("content_block_delta", {"index": 0, "delta": {"type": "text_delta", "text": text}}),
        ("content_block_stop", {"index": 0}),
        ("message_delta", {"delta": {"stop_reason": reason, "stop_sequence": None}, "usage": {"output_tokens": 1}}),
        ("message_stop", {}),
    ]
    return "".join(f"event: {kind}\ndata: {json.dumps({'type': kind, **data})}\n\n" for kind, data in events).encode()


class CloudCase(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.server = ThreadingHTTPServer(("127.0.0.1", 0), Provider)
        threading.Thread(target=cls.server.serve_forever, daemon=True).start()
        cls.origin = f"http://127.0.0.1:{cls.server.server_port}"

    @classmethod
    def tearDownClass(cls):
        cls.server.shutdown()
        cls.server.server_close()

    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.path = Path(folder.name) / "ai-settings.json"
        clean = {info["env"]: "" for info in cloud_ai.PROVIDERS.values() if info["env"]}
        for change in (patch.object(cloud_ai, "SETTINGS_PATH", self.path), patch.object(cloud_ai, "ENABLED", True),
                       patch.object(cloud_ai, "EMBED_DIM", 1024), patch.dict(os.environ, {**clean, "NO_PROXY": "127.0.0.1"})):
            change.start()
            self.addCleanup(change.stop)
        Provider.calls, Provider.script = [], []

    def use(self, provider, **roles):
        """Point a provider at the stand-in. Settings itself accepts only https."""
        base = self.origin + ("" if provider == "anthropic" else "/compatible-mode/v1")
        self.path.write_text(json.dumps({"providers": {provider: {"base_url": base, "api_key": SECRET}},
                                         "roles": {k: {"provider": provider, "model": v} for k, v in roles.items()}}))

    def ask(self, role="chat", **extra):
        return cloud_ai.post_chat("", {"model": None, "messages": [
            {"role": "system", "content": "Be brief."}, {"role": "user", "content": "Hi"}], **extra}, role=role).json()


class SettingsTest(CloudCase):
    def test_keys_are_private_and_never_returned(self):
        cloud_ai.save_provider("openai", SECRET)
        self.assertEqual(stat.S_IMODE(self.path.stat().st_mode), 0o600)
        self.assertNotIn(SECRET, json.dumps(cloud_ai.public()))
        cloud_ai.save_provider("openai", clear=True)
        self.assertNotIn(SECRET, self.path.read_text())

    def test_a_saved_key_is_not_sent_to_a_new_address(self):
        cloud_ai.save_provider("custom", SECRET, "https://one.example/v1")
        with self.assertRaisesRegex(ValueError, "again"):
            cloud_ai.save_provider("custom", "", "https://two.example/v1")
        cloud_ai.save_provider("custom", "other", "https://two.example/v1")

    def test_unsafe_addresses_and_keys_are_refused(self):
        for base in ("http://a.example/v1", "https://u:p@a.example/v1", "https://a.example/v1?k=1", "https://a.example:8443/v1",
                     "https://a.example/v1/chat/completions", ""):
            with self.assertRaises(ValueError, msg=base):
                cloud_ai.save_provider("custom", SECRET, base)
        with self.assertRaises(ValueError):
            cloud_ai.save_provider("alibaba", SECRET, "https://aliyuncs.com.example/v1")
        for key in ("two words", "ключ", "a\nb"):
            with self.assertRaises(ValueError):
                cloud_ai.save_provider("openai", key)

    def test_recommended_models_fill_only_unset_tasks_and_stay_put(self):
        cloud_ai.save_provider("anthropic", SECRET)
        cloud_ai.pin()
        self.assertTrue(cloud_ai.ready("chat") and cloud_ai.ready("background"))
        self.assertFalse(cloud_ai.ready("embedding"))
        cloud_ai.save_provider("openrouter", SECRET)
        cloud_ai.pin()
        self.assertEqual(cloud_ai.role("chat")["provider"], "anthropic")
        self.assertEqual(cloud_ai.role("embedding")["provider"], "openrouter")
        self.assertTrue(cloud_ai.ready("rerank"))
        cloud_ai.save_roles({"rerank": {"provider": "", "model": ""}}, True)
        cloud_ai.pin()
        self.assertFalse(cloud_ai.ready("rerank"))

    def test_roles_need_a_connected_provider_that_supports_the_task(self):
        cloud_ai.save_provider("anthropic", SECRET)
        for name, provider in (("embedding", "anthropic"), ("rerank", "openai"), ("chat", "openai"), ("chat", "nobody")):
            with self.assertRaises(ValueError):
                cloud_ai.save_roles({name: {"provider": provider, "model": "x"}}, True)

    def test_environment_key_is_used_but_not_copied(self):
        with patch.dict(os.environ, {"OPENAI_API_KEY": SECRET}):
            cloud_ai.pin()
            self.assertEqual(cloud_ai.public()["ready"]["chat"], True)
        self.assertNotIn(SECRET, self.path.read_text())


class ChatTest(CloudCase):
    def test_openai_format_and_provider_limits(self):
        self.use("openai", chat="gpt")
        self.assertEqual(self.ask()["message"]["content"], "Hello")
        path, body, headers = Provider.calls[0]
        self.assertTrue(path.endswith("/v1/chat/completions"))
        self.assertEqual(headers["authorization"], "Bearer " + SECRET)
        self.assertIn("max_completion_tokens", body)
        self.assertNotIn("temperature", body)

    def test_structured_output_falls_back_to_the_prompt(self):
        self.use("openrouter", chat="m")
        Provider.script = [(400, "{}"), (200, sse('{"a":1}').decode())]
        self.assertEqual(self.ask(format={"type": "object"})["message"]["content"], '{"a":1}')
        self.assertIn("response_format", Provider.calls[0][1])
        self.assertNotIn("response_format", Provider.calls[1][1])
        self.assertIn('{"type": "object"}', Provider.calls[1][1]["messages"][0]["content"])

    def test_qwen_json_turns_thinking_off(self):
        self.use("alibaba", chat="qwen")
        self.ask(format={"type": "object"})
        self.assertIs(Provider.calls[0][1]["enable_thinking"], False)
        self.assertEqual(Provider.calls[0][1]["response_format"], {"type": "json_object"})

    def test_errors_are_plain_and_hold_no_key_or_response(self):
        self.use("openai", chat="gpt")
        for status, words in ((401, "API key"), (402, "credit"), (404, "another model"), (429, "quota"), (503, "unavailable")):
            Provider.script = [(status, json.dumps({"error": {"message": "leak " + SECRET}}))]
            with self.assertRaises(cloud_ai.CloudAIError) as caught:
                self.ask()
            self.assertIn(words, str(caught.exception))
            self.assertNotIn("leak", str(caught.exception))

    def test_an_interrupted_answer_is_an_error_and_a_long_one_is_marked(self):
        self.use("openai", chat="gpt")
        Provider.script = [(200, sse("Half", reason=None).decode()), (200, sse("Cut", reason="length").decode()),
                           (200, 'data: {"error":{"code":429,"message":"x"}}\n\n')]
        with self.assertRaisesRegex(cloud_ai.CloudAIError, "interrupted"):
            self.ask()
        self.assertEqual(self.ask()["done_reason"], "length")
        with self.assertRaisesRegex(cloud_ai.CloudAIError, "quota"):
            self.ask()

    def test_claude_messages(self):
        self.use("anthropic", chat="claude-opus-5-6")
        self.assertEqual(self.ask(format={"type": "object", "properties": {"a": {"type": "string"}}})["message"]["content"],
                         "Hello from Claude")
        _, body, headers = Provider.calls[0]
        self.assertEqual(headers["authorization"], "Bearer " + SECRET)
        self.assertEqual(body["system"], "Be brief.")
        self.assertEqual([m["role"] for m in body["messages"]], ["user"])
        self.assertEqual(body["output_config"]["effort"], "medium")
        self.assertEqual(body["output_config"]["format"]["type"], "json_schema")
        self.assertFalse({"temperature", "top_p", "thinking"} & set(body))
        Provider.script = [(200, claude("", "refusal").decode()), (401, "{}")]
        with self.assertRaisesRegex(cloud_ai.CloudAIError, "declined"):
            self.ask()
        with self.assertRaisesRegex(cloud_ai.CloudAIError, "API key"):
            self.ask()

    def test_images_accept_data_urls(self):
        self.use("openai", chat="gpt")
        cloud_ai.post_chat("", {"messages": [{"role": "user", "content": "See", "images": ["data:image/png;base64,iVBORw0"]}]},
                           role="chat").json()
        self.assertEqual(Provider.calls[0][1]["messages"][0]["content"][1]["image_url"]["url"], "data:image/png;base64,iVBORw0")

    def test_local_installations_still_call_their_own_server(self):
        with patch.object(cloud_ai, "ENABLED", False), patch.object(cloud_ai.requests, "post") as post:
            cloud_ai.post_chat("http://model:1/", {"model": "local"}, timeout=5)
        post.assert_called_once_with("http://model:1/api/chat", json={"model": "local"}, timeout=5)


class RetrievalTest(CloudCase):
    def test_vectors_match_the_index_and_batches_are_small_for_alibaba(self):
        self.use("alibaba", embedding="text-embedding-v4")
        vectors = cloud_ai.encoder().encode([f"passage {n}" for n in range(14)])
        self.assertEqual(vectors.shape, (14, 1024))
        self.assertTrue(all(len(body["input"]) <= 10 for _, body, _ in Provider.calls))
        self.assertEqual(Provider.calls[0][1]["dimensions"], 1024)

    def test_a_model_of_another_size_is_refused(self):
        self.use("custom", embedding="fixed-size")
        with self.assertRaisesRegex(cloud_ai.CloudAIError, "1536 dimensions"):
            cloud_ai.encoder().encode_query("q")

    def test_rerank_order_and_alibaba_path(self):
        for provider, end in (("alibaba", "/compatible-api/v1/reranks"), ("openrouter", "/compatible-mode/v1/rerank")):
            self.use(provider, rerank="r")
            scores = cloud_ai.reranker().predict([("q", "one"), ("q", "two")])
            self.assertGreater(scores[1], scores[0])
            self.assertTrue(Provider.calls[-1][0].endswith(end))

    def test_model_list_is_filtered_by_task(self):
        self.use("openai")
        self.assertEqual(cloud_ai.list_models("openai", "chat"), ["gpt-a"])
        self.assertEqual(cloud_ai.list_models("openai", "embedding"), ["text-embedding-3-small"])


class LightPdfTest(unittest.TestCase):
    def test_sections_references_and_running_heads(self):
        import pymupdf
        from ingest.light_pdf import extract
        with tempfile.TemporaryDirectory() as folder:
            path = Path(folder) / "paper.pdf"
            document = pymupdf.open()
            for number in range(3):
                page = document.new_page()
                page.insert_text((60, 30), "Journal of Test Bubbles", fontsize=8)
                page.insert_text((300, 820), str(number + 1), fontsize=8)
            page = document[0]
            page.insert_text((60, 80), "Stability of bulk nanobubbles", fontsize=18)
            page.insert_text((60, 120), "Abstract", fontsize=12, fontname="hebo")
            page.insert_textbox((60, 140, 530, 300), "Bubbles were followed for a day in water. " * 8, fontsize=10)
            document[1].insert_text((60, 80), "2. Results and Discussion", fontsize=12, fontname="hebo")
            document[1].insert_textbox((60, 100, 530, 300), "The size did not change over time. " * 8, fontsize=10)
            document[2].insert_text((60, 80), "References", fontsize=12, fontname="hebo")
            document[2].insert_text((60, 110), "[1] Doe, J. Langmuir 2020.", fontsize=10)
            document.save(path)
            title, sections, references = extract(path)
        self.assertEqual(title, "Stability of bulk nanobubbles")
        self.assertEqual([(s["name"], s["page_start"]) for s in sections], [("Abstract", 1), ("2. Results and Discussion", 2)])
        self.assertIn("Langmuir", references)
        self.assertNotIn("Journal of Test", json.dumps(sections))


if __name__ == "__main__":
    unittest.main()
