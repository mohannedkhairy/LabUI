"""Web search must query engines plainly and rank academic sources itself.

The old `site:... OR site:...` query filter is rejected or ignored by every
current ddgs backend, so it made the first attempt always fail. These checks
pin the plain-query behavior, the retry, and the academic ranking.
"""
import sys
import unittest
from pathlib import Path
from unittest.mock import MagicMock, patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "Local_Rag" / "rag"))
from retrieval import web_search as ws


def _ddgs_mock(results=None, side_effect=None):
    """A DDGS class mock whose context manager yields a .text mock."""
    instance = MagicMock()
    if side_effect is not None:
        instance.text.side_effect = side_effect
    else:
        instance.text.return_value = results or []
    cls = MagicMock()
    cls.return_value.__enter__.return_value = instance
    return cls, instance


def _result(href, title="t", body="b"):
    return {"href": href, "title": title, "body": body}


class WebSearchTests(unittest.TestCase):
    def test_results_without_a_web_address_are_dropped(self):
        cls, _ = _ddgs_mock([_result("/goto?url=abc"), _result("javascript:alert(1)"), _result("https://example.com/a")])
        with patch("ddgs.DDGS", cls):
            results = ws.web_search("nanobubble stability", max_results=4)
        self.assertEqual([r["url"] for r in results], ["https://example.com/a"])

    def test_query_is_plain_and_uses_multi_engine_fallback(self):
        cls, instance = _ddgs_mock([_result("https://example.com/a")])
        with patch("ddgs.DDGS", cls):
            results = ws.web_search("nanobubble stability", max_results=4)
        self.assertEqual(len(results), 1)
        args, kwargs = instance.text.call_args
        self.assertEqual(args[0], "nanobubble stability")
        self.assertNotIn("site:", args[0])
        self.assertEqual(kwargs.get("backend"), "auto")
        self.assertEqual(kwargs.get("max_results"), 12)

    def test_academic_sources_rank_first_and_blocklist_is_dropped(self):
        cls, _ = _ddgs_mock([
            _result("https://reddit.com/r/nanobubbles"),
            _result("https://example.com/blog"),
            _result("https://arxiv.org/abs/1234.5678"),
            _result("https://www.sciencedirect.com/science/article/pii/S1"),
        ])
        with patch("ddgs.DDGS", cls):
            results = ws.web_search("nanobubbles", max_results=6)
        self.assertEqual([r["index"] for r in results], [1, 2, 3])
        self.assertEqual(results[0]["url"], "https://arxiv.org/abs/1234.5678")
        self.assertEqual(results[1]["url"], "https://www.sciencedirect.com/science/article/pii/S1")
        self.assertEqual(results[2]["url"], "https://example.com/blog")

    def test_max_results_caps_output(self):
        cls, _ = _ddgs_mock([_result(f"https://example.com/{i}") for i in range(10)])
        with patch("ddgs.DDGS", cls):
            results = ws.web_search("q", max_results=3)
        self.assertEqual(len(results), 3)

    def test_transient_failure_is_retried_after_a_pause(self):
        cls, instance = _ddgs_mock(side_effect=[Exception("202 challenge"), [_result("https://example.com/ok")]])
        with patch("ddgs.DDGS", cls), patch.object(ws.time, "sleep") as sleep:
            results = ws.web_search("q")
        self.assertEqual(len(results), 1)
        self.assertEqual(instance.text.call_count, 2)
        sleep.assert_called_once()

    def test_empty_first_attempt_is_retried(self):
        cls, instance = _ddgs_mock(side_effect=[[], [_result("https://example.com/ok")]])
        with patch("ddgs.DDGS", cls), patch.object(ws.time, "sleep"):
            results = ws.web_search("q")
        self.assertEqual(len(results), 1)
        self.assertEqual(instance.text.call_count, 2)

    def test_all_attempts_failing_returns_empty_without_raising(self):
        cls, instance = _ddgs_mock(side_effect=Exception("rate limited"))
        with patch("ddgs.DDGS", cls), patch.object(ws.time, "sleep"):
            results = ws.web_search("q")
        self.assertEqual(results, [])
        self.assertEqual(instance.text.call_count, 2)


if __name__ == "__main__":
    unittest.main()
