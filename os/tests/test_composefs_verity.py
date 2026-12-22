"""A partial scan must never certify an installed composefs repository."""
import errno
import importlib.util
import os
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

SCRIPT = Path(__file__).resolve().parents[1] / "dev/check-composefs-verity.py"
spec = importlib.util.spec_from_file_location("verity", SCRIPT)
verity = importlib.util.module_from_spec(spec)
spec.loader.exec_module(verity)


class VerityTests(unittest.TestCase):
    def test_partial_scan(self):
        with tempfile.TemporaryDirectory() as root:
            (Path(root) / "object").touch()
            shard = Path(root) / "ab"
            shard.mkdir()
            scan = os.scandir

            def unreadable(path):
                if Path(path) == shard:
                    raise OSError(errno.ENOMEM, "out of memory", path)
                return scan(path)

            with patch("os.scandir", unreadable), patch("fcntl.ioctl"), self.assertRaises(OSError) as raised:
                verity.check_objects(root)
            self.assertEqual(raised.exception.errno, errno.ENOMEM)

    def test_measurement(self):
        with tempfile.TemporaryDirectory() as root, patch("fcntl.ioctl") as measure:
            self.assertFalse(verity.check_objects(root))
            (Path(root) / "object").touch()
            self.assertTrue(verity.check_objects(root))
            measure.side_effect = OSError(errno.ENODATA, "no digest")
            self.assertFalse(verity.check_objects(root))
            measure.side_effect = OSError(errno.EIO, "read failed")
            with self.assertRaises(OSError) as raised:
                verity.check_objects(root)
            self.assertEqual(raised.exception.errno, errno.EIO)


if __name__ == "__main__":
    unittest.main()
