import unittest
from publication import validate


class Gate(unittest.TestCase):
    def test_only_same_push(self):
        run = dict(head_sha="abc", head_branch="main", event="push",
                   conclusion="success", path=".github/workflows/web.yml",
                   repository={"full_name": "a/b"})
        validate(run, "abc", "a/b", "web")
        for key, value in dict(head_sha="old", head_branch="dev", event="pull_request",
                               conclusion="failure", path="other", repository={}).items():
            with self.assertRaises(ValueError):
                validate({**run, key: value}, "abc", "a/b", "web")

    def test_windows_only(self):
        from publication import TARGETS
        self.assertEqual(TARGETS, ("x86_64-pc-windows-msvc",))
