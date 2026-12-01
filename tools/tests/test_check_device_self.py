import unittest
from pathlib import Path

from tools.policy.check_device_self import STARTS, violations

AWAY = Path("crates/core/tilo-runtime/src/device/workspaces.rs")
START = Path(sorted(STARTS)[0])
CALL = "fn make(key: Key) { let _ = DeviceSelf::of_the_device_key(key); }\n"


def found(relative: Path, text: str) -> list[str]:
    return [violation.what for violation in violations(relative, text)]


class DeviceSelfTests(unittest.TestCase):
    def test_a_production_call_away_from_a_start_is_reported(self):
        self.assertEqual(len(found(AWAY, CALL)), 1)

    def test_a_production_call_at_a_start_is_allowed(self):
        self.assertEqual([], found(START, CALL))

    def test_the_constructor_itself_is_no_call(self):
        definition = (
            "impl DeviceSelf {\n"
            "    pub fn of_the_device_key(key: Ed25519SigningKey) -> Arc<Self> {\n"
            "        Arc::new(Self { _key: key })\n"
            "    }\n"
            "}\n"
        )
        self.assertEqual([], found(AWAY, definition))

    def test_a_cfg_test_item_is_test_code(self):
        gated = "#[cfg(test)]\nmod tests {\n" + CALL + "}\n"
        self.assertEqual([], found(AWAY, gated))

    def test_a_test_naming_cfg_item_is_test_code(self):
        gated = '#[cfg(any(test, feature = "test-support"))]\n' + CALL
        self.assertEqual([], found(AWAY, gated))

    def test_a_module_gated_test_file_is_test_code(self):
        gated = (
            "#![cfg(all(any(test, feature = \"test-support\"), target_os = \"linux\"))]\n"
            + CALL
        )
        self.assertEqual([], found(AWAY, gated))

    def test_a_test_file_is_test_code(self):
        self.assertEqual([], found(Path("crates/core/x/src/thing_tests.rs"), CALL))
        self.assertEqual(
            [], found(Path("crates/core/x/tests/it.rs"), CALL)
        )

    def test_a_production_cfg_item_is_still_production(self):
        gated = '#[cfg(feature = "apps")]\nmod apps {\n' + CALL + "}\n"
        self.assertEqual(len(found(AWAY, gated)), 1)

    def test_a_call_after_a_test_module_is_still_production(self):
        text = "#[cfg(test)]\nmod tests {\n}\n" + CALL
        self.assertEqual(len(found(AWAY, text)), 1)


if __name__ == "__main__":
    unittest.main()
