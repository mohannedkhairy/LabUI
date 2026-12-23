"""Earlier turns of a conversation, sent so the model can follow up on them."""
from generation.citations import strip_model_references

MAX_PAIRS = 4
MAX_CHARACTERS = 12_000
RULE = ("\nUse earlier turns to interpret follow-up questions. Earlier answers are context only. "
        "Source numbers are local to each answer. Cite only current excerpts using the current numbering. "
        "If evidence is missing, say so.")


def _clip(text, limit):
    return text if len(text) <= limit else text[:max(limit - 1, 0)] + "…"


def _pairs(turns):
    question = None
    for turn in turns:
        if turn["role"] == "user":
            question = turn["content"].strip()
        elif question and turn["content"].strip():
            yield question, turn
            question = None


def messages(turns):
    """The latest question and answer pairs, oldest first, within a fixed size."""
    chosen, remaining = [], MAX_CHARACTERS
    for question, turn in reversed(list(_pairs(turns))):
        if len(chosen) == MAX_PAIRS or remaining < 200:
            break
        sources = "".join(f"\n[{card['n']}] {str(card['paper_id'])[:128]} | {str(card.get('title') or '')[:100]}"
                          for card in turn.get("sources") or [] if card.get("n") and card.get("paper_id"))
        answer = strip_model_references(turn["content"]).strip()
        if sources:
            answer = "Source IDs for this earlier answer only:" + sources[:2400] + "\n\n" + answer
        question = _clip(question, remaining // 2)
        answer = _clip(answer, remaining - len(question))
        remaining -= len(question) + len(answer)
        chosen.append([{"role": "user", "content": question}, {"role": "assistant", "content": answer}])
    return [message for pair in reversed(chosen) for message in pair]


def include(prompt, earlier):
    if earlier:
        prompt[0]["content"] += RULE
        prompt[1:1] = earlier
    return prompt


def search_text(query, turns):
    """A short follow-up ("and at higher salinity?") has too few words to find papers by itself."""
    last = next((t["content"] for t in reversed(turns) if t["role"] == "user"), "")
    return f"{last[:400]}\n{query}" if last and len(query.split()) < 12 else query
