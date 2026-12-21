"""Which changes to a package can change what the packages built on it compile against."""
from __future__ import annotations

from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "tools"))
from ci import rust_surface  # noqa: E402

BASE = """use std::fmt;

/// A thing.
pub struct Thing {
    pub size: u32,
    hidden: u32,
}

pub enum Kind {
    One,
    Two,
}

pub trait Shape {
    fn area(&self) -> u32;
}

impl Thing {
    pub fn new(
        size: u32,
    ) -> Self {
        let hidden = size * 2;
        Self { size, hidden }
    }

    fn helper(&self) -> u32 {
        self.hidden
    }
}

pub(crate) fn inner(value: u32) -> u32 {
    value + 1
}

#[cfg(test)]
mod tests {
    #[test]
    fn works() {
        assert_eq!(super::inner(1), 2);
    }
}
"""


class Reaches(unittest.TestCase):
    def setUp(self):
        self.temporary = tempfile.TemporaryDirectory()
        self.root = Path(self.temporary.name)
        self.git("init", "-q")
        self.write("lib/src/lib.rs", BASE)
        self.write("lib/tests/it.rs", "#[test]\nfn it() {}\n")
        self.write("lib/build.rs", "fn main() {}\n")
        self.base = self.commit()

    def tearDown(self):
        self.temporary.cleanup()

    def git(self, *args):
        return subprocess.run(["git", "-c", "core.hooksPath=/dev/null", "-c", "user.name=t",
                               "-c", "user.email=t@example.com", "-C", str(self.root), *args],
                              capture_output=True, text=True, check=True).stdout

    def write(self, name, text):
        path = self.root / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text)

    def commit(self):
        self.git("add", "--", ".")
        self.git("commit", "-qm", "change", "--allow-empty")
        return self.git("rev-parse", "HEAD").strip()

    def reaches(self, before, after, path="lib/src/lib.rs"):
        self.write(path, BASE.replace(before, after) if path == "lib/src/lib.rs" else after)
        head = self.commit()
        return rust_surface.change_reaches(self.root, self.base, head, "lib", [path])

    def test_a_function_body_reaches_no_dependant(self):
        self.assertFalse(self.reaches("let hidden = size * 2;", "let hidden = size * 3;"))

    def test_a_private_function_and_a_crate_visible_one_reach_no_dependant(self):
        self.assertFalse(self.reaches("fn helper(&self) -> u32 {", "fn helper(&self) -> u64 {"))
        self.assertFalse(self.reaches("pub(crate) fn inner(value: u32)",
                                      "pub(crate) fn inner(value: u64)"))

    def test_a_unit_test_reaches_no_dependant(self):
        self.assertFalse(self.reaches("assert_eq!(super::inner(1), 2);",
                                      "assert_eq!(super::inner(2), 3);"))
        self.assertFalse(self.reaches("", "#[test]\nfn more() {}\n", "lib/tests/it.rs"))
        self.assertFalse(self.reaches("", "pub fn helper() {}\n", "lib/src/thing_tests.rs"))

    def test_a_comment_reaches_no_dependant(self):
        self.assertFalse(self.reaches("/// A thing.", "/// A thing, sized."))

    def test_a_public_signature_reaches_dependants(self):
        self.assertTrue(self.reaches("pub fn new(", "pub fn create("))
        self.assertTrue(self.reaches("pub(crate) fn inner", "pub fn inner"))

    def test_a_parameter_of_a_public_function_on_its_own_line_reaches_dependants(self):
        self.assertTrue(self.reaches("        size: u32,\n    ) -> Self {",
                                     "        size: u64,\n    ) -> Self {"))

    def test_a_private_field_of_a_public_struct_reaches_dependants(self):
        # A field changes what a dependant's struct literal or auto traits see.
        self.assertTrue(self.reaches("    hidden: u32,\n}", "    hidden: u64,\n}"))

    def test_a_variant_of_a_public_enum_reaches_dependants(self):
        # A dependant's exhaustive match stops compiling.
        self.assertTrue(self.reaches("    Two,\n}", "    Two,\n    Three,\n}"))

    def test_a_public_trait_item_reaches_dependants(self):
        self.assertTrue(self.reaches("    fn area(&self) -> u32;",
                                     "    fn area(&self) -> u32;\n    fn side(&self) -> u32;"))

    def test_an_impl_or_an_attribute_reaches_dependants(self):
        self.assertTrue(self.reaches("impl Thing {", "impl fmt::Debug for Kind {\n"
                                     "    fn fmt(&self, _: &mut fmt::Formatter) -> fmt::Result "
                                     "{ Ok(()) }\n}\n\nimpl Thing {"))
        self.assertTrue(self.reaches("pub enum Kind {", "#[non_exhaustive]\npub enum Kind {"))

    def test_private_helper_can_be_added_and_removed_without_rebuilding_dependants(self):
        helper = """
struct Pending {
    size: u32,
}

impl Pending {
    fn size(&self) -> u32 {
        let _label = r#"}"#;
        self.size
    }
}
"""
        path = "lib/src/lib.rs"
        self.write(path, BASE + helper)
        head = self.commit()
        for before, after in [(self.base, head), (head, self.base)]:
            self.assertFalse(rust_surface.change_reaches(self.root, before, after, "lib", [path]))

    def test_trait_public_and_generated_methods_still_reach_dependants(self):
        for body in [
            "impl Shape for Pending {\n    fn area(&self) -> u32 { 1 }\n}",
            "impl Pending {\n    pub fn new() -> Self { Self {} }\n}",
            "impl Pending {\n    methods!();\n}",
            "impl Pending {\n    #[make_public]\n    fn size(&self) -> u32 { 1 }\n}",
        ]:
            with self.subTest(body=body):
                self.assertTrue(self.reaches(BASE, BASE + "\nstruct Pending {}\n" + body + "\n"))

    def test_moving_unchanged_public_methods_to_a_private_type_reaches_dependants(self):
        self.assertTrue(self.reaches("impl Thing {", "struct Pending {}\nimpl Pending {"))

    def test_the_build_script_and_the_manifest_reach_dependants(self):
        self.assertTrue(self.reaches("", "fn main() { println!(); }\n", "lib/build.rs"))
        self.assertTrue(self.reaches("", "[package]\nname = \"lib\"\n", "lib/Cargo.toml"))

    def test_manifest_test_and_dev_dependency_edits_reach_no_dependant(self):
        self.write(
            "lib/Cargo.toml",
            '[package]\nname = "lib"\nversion = "0.1.0"\n\n[dependencies]\nfoo = "1"\n',
        )
        base = self.commit()
        self.write(
            "lib/Cargo.toml",
            '[package]\nname = "lib"\nversion = "0.1.0"\n\n[dependencies]\nfoo = "1"\n\n'
            '[dev-dependencies]\nbar = "1"\n\n[[test]]\nname = "it_extra"\npath = "tests/it_extra.rs"\n',
        )
        head = self.commit()
        self.assertFalse(rust_surface.change_reaches(self.root, base, head, "lib", ["lib/Cargo.toml"]))

        self.write(
            "lib/Cargo.toml",
            '[package]\nname = "lib"\nversion = "0.1.0"\n\n[dependencies]\nfoo = "1"\nbaz = "2"\n\n'
            '[dev-dependencies]\nbar = "1"\n\n[[test]]\nname = "it_extra"\npath = "tests/it_extra.rs"\n',
        )
        head2 = self.commit()
        self.assertTrue(rust_surface.change_reaches(self.root, head, head2, "lib", ["lib/Cargo.toml"]))

    def test_a_deleted_public_item_reaches_dependants(self):
        self.assertTrue(self.reaches("pub trait Shape {\n    fn area(&self) -> u32;\n}\n", ""))


if __name__ == "__main__":
    unittest.main()
