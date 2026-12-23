import unittest
import trials

class Judge(unittest.TestCase):
    def test_grounding(self):
        row = dict(answer="Lyon", source="a", evidence={"a":"Ville = Lyon"})
        self.assertTrue(trials.grade(row,dict(answer="Lyon",source="a"))["success"])
        for reply in [dict(answer="Lyon",source="b"),dict(answer="Nice",source="a"),{}]:
            self.assertFalse(trials.grade(row,reply)["success"])
        self.assertFalse(trials.grade(dict(row,evidence={}),dict(answer="Lyon",source="a"))["success"])
        none = dict(row,answer=None,source=None)
        self.assertFalse(trials.grade(none,{})["success"])
        self.assertTrue(trials.grade(none,dict(answer=None,source=None))["success"])
