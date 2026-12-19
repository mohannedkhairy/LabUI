import unittest

from journals_compare import diff


class JournalComparisonTests(unittest.TestCase):
    def test_only_raw_similarity_has_tolerance(self):
        a = [{"score": 0.1234, "nearest_articles": [{"similarity": 0.1234}]}]
        b = [{"score": 0.1234, "nearest_articles": [{"similarity": 0.1234 + 1e-12}]}]
        self.assertEqual(diff(a, b), [])
        b[0]["score"] += 1e-12
        self.assertEqual(len(diff(a, b)), 1)
        self.assertIn("/score", diff(a, b)[0])

    def test_decomposition_is_exact(self):
        self.assertTrue(diff([{"decomposition": {"scope": 0.5}}],
                             [{"decomposition": {"scope": 0.5 + 1e-12}}]))

    def test_invalid_numbers_and_types_are_rejected(self):
        for value in (float("nan"), float("inf"), True, "0.5"):
            self.assertTrue(diff(0.5, value))

    def test_structure_and_order_are_exact(self):
        self.assertTrue(diff([{"id": "a"}, {"id": "b"}],
                             [{"id": "b"}, {"id": "a"}]))
        self.assertTrue(diff({"rank": None}, {}))


if __name__ == "__main__":
    unittest.main()
