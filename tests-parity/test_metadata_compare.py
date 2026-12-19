import unittest

from metadata_compare import compare


class MetadataComparisonTests(unittest.TestCase):
    def record(self, **values):
        return {"id": "paper", "verified_title": "flow",
                "verified_authors": ["Alice Smith"], "year_from_reference_front": 2024,
                **values}

    def test_only_titles_normalize_ligatures(self):
        self.assertEqual(compare([self.record(verified_title="ﬂow")], [self.record()]), [])
        self.assertTrue(compare([self.record(verified_authors=["ﬁnn Smith"])],
                                [self.record(verified_authors=["finn Smith"])]))

    def test_years_titles_and_order_must_match(self):
        for values in ({"year_from_reference_front": 2023}, {"year_from_reference_front": 2024.0},
                       {"verified_title": None},
                       {"verified_title": "different"}, {"id": "another"}):
            self.assertTrue(compare([self.record()], [self.record(**values)]))

    def test_structure_is_not_ignored(self):
        self.assertTrue(compare([self.record()], []))
        self.assertTrue(compare([self.record()], [{"id": "paper"}]))


if __name__ == "__main__":
    unittest.main()
