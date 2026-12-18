# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 Nyabi (nyabi-gh)

import unittest

from tools.strings_to_ftl import plain, value


class FluentArguments(unittest.TestCase):
    def test_numbered_arguments_are_whole_tokens(self):
        names = [f"arg{i}" for i in range(1, 11)]
        text = " ".join(f"%{i}" for i in range(1, 11))
        expected = " ".join("{ $" + name + " }" for name in names)
        self.assertEqual(value(plain(text, names)), expected)
        with self.assertRaises(ValueError):
            plain("%1 %10", ["one"])
        with self.assertRaises(ValueError):
            plain("%2", ["one", "two"])

    def test_escaped_percent_is_not_an_argument(self):
        self.assertEqual(value(plain("%%1 100%", [])), "%1 100%")
        self.assertEqual(value(plain("%%1 %1%", ["amount"])), "%1 { $amount }%")
        with self.assertRaises(ValueError):
            plain("%%1", ["amount"])

    def test_hyphenated_names_in_a_sentence(self):
        self.assertEqual(value(plain("Open %1 now", ["file-name"])), "Open { $file-name } now")
        with self.assertRaises(ValueError):
            plain("%1", ["file name"])
