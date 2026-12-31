import unittest

import agent_loop


class AgentLoopTests(unittest.TestCase):
    def test_deterministic_independent_result(self):
        self.assertEqual(agent_loop.recurrence(0), 7)
        self.assertEqual(agent_loop.recurrence(1), 337914)
        self.assertEqual(agent_loop.recurrence(2), (337914 * 48271 + 17) % 2147483647)
        for text in agent_loop.sources(2).values():
            self.assertIn(str(agent_loop.recurrence(2)), text)

    def test_large_guide_fixture_has_a_shared_callee_and_fixed_test_cap(self):
        text = agent_loop.fixture(90)
        self.assertEqual(text.count("fn f"), 90)
        self.assertEqual(text.count("identity(x)"), 90)
        self.assertEqual(text.count('test "case '), 64)
        self.assertEqual(agent_loop.fixture(1).count('test "case '), 1)
