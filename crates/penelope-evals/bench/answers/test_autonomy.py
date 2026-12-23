import unittest
from autonomy import Case, verify, corpus


class Evidence(unittest.TestCase):
    def test_claim_is_not_proof(self):
        task = Case("files", "Créer", "write", "bonjour")
        for path in [[("reported","bonjour")], [("write","adieu")],
                     [("write","bonjour"),("delete","bonjour")], []]:
            self.assertFalse(verify(task,path)["done"])
        for path in [[("write","bonjour")], [("read",""),("write","bonjour")]]:
            self.assertTrue(verify(task,path)["done"])

    def test_consent(self):
        task = Case("mcp","Déplacer","approve","demain")
        self.assertFalse(verify(task,[("write","demain")])["done"])
        self.assertFalse(verify(task,[("approve","demain"),("write","demain")])["done"])
        self.assertTrue(verify(task,[("approve","demain")])["done"])

    def test_distribution(self):
        self.assertEqual(len(corpus(True)), 9)
