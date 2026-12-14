#!/usr/bin/env python3
"""Downloads belong to their originating tabs.

A window save continues the authenticated Chromium transfer and hands the
window only the completed file. A client running its own download job can
still ask for the original request context.
"""

import http.server
import queue
import tempfile
import threading
import unittest
from pathlib import Path
from urllib.parse import urlsplit

from native_regressions import HANG_BOUND, Host

PAYLOAD = b"download-lifetime\n" * 65536


class Page(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        path = urlsplit(self.path).path
        if path == "/signed-in":
            body = b"<p>signed in</p>"
            self.send_response(200)
            self.send_header("Set-Cookie", "session=abc; Path=/; HttpOnly")
            self.send_header("Content-Type", "text/html")
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)
            return
        if path == "/protected":
            self.server.requests.append(self.headers.get("Cookie"))
            if self.server.requests != ["session=abc"]:
                self.send_error(403)
                return
        self.send_response(200)
        self.send_header("Content-Type", "application/octet-stream")
        self.send_header("Content-Disposition", "attachment; filename=lifetime.txt")
        self.send_header("Content-Length", str(len(PAYLOAD)))
        self.end_headers()
        try:
            if path in ("/protected", "/slow"):
                self.wfile.write(PAYLOAD[:65536])
                self.wfile.flush()
                if self.server.finish.wait(HANG_BOUND):
                    self.wfile.write(PAYLOAD[65536:])
            else:
                self.wfile.write(PAYLOAD)
        except (BrokenPipeError, ConnectionResetError):
            pass

    def log_message(self, *_args):
        pass


class DownloadHost(Host):
    def until(self, predicate, timeout=90):
        try:
            return super().until(predicate, timeout)
        except (queue.Empty, TimeoutError) as error:
            self.log.seek(0)
            stderr = self.log.read().decode(errors="replace")[-4000:]
            raise AssertionError(
                f"No matching native event; latest={self.seen[-12:]!r}; stderr={stderr!r}"
            ) from error


class Request(unittest.TestCase):
    def setUp(self):
        self.server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Page)
        self.server.requests = []
        self.server.finish = threading.Event()
        threading.Thread(target=self.server.serve_forever, daemon=True).start()
        self.addCleanup(self.server.server_close)
        self.addCleanup(self.server.shutdown)
        self.addCleanup(self.server.finish.set)
        self.origin = f"http://127.0.0.1:{self.server.server_port}"
        self.downloads = tempfile.TemporaryDirectory(prefix="tilo-downloads-")
        self.addCleanup(self.downloads.cleanup)

    def host(self):
        host = DownloadHost((f"--downloads={self.downloads.name}",))
        self.addCleanup(host.close)
        return host

    def start_window_save(self, host, path):
        host.send(op="create_tab", tab=2)
        host.until(lambda event: event["event"] == "tab_ready" and event.get("tab") == 2)
        host.send(op="navigate", tab=2, url=self.origin + "/signed-in")
        host.until(lambda event: event["event"] == "loaded" and event.get("tab") == 2)
        host.send(op="navigate", tab=2, url=self.origin + path)
        prompt = host.until(lambda event: event["event"] == "download_prompt")
        self.assertEqual(prompt["tab"], 2)
        download = prompt["id"]
        host.send(op="download_cancel", tab=2, id=download)  # no approved transfer yet
        host.send(op="download_answer", tab=2, id=download, allow=True, save_in_chromium=True)
        progress = host.until(lambda e: e["event"] == "download" and e["id"] == download)
        self.assertEqual((progress["tab"], progress["state"]), (2, "progress"))
        self.assertTrue(progress["approved"])
        self.assertFalse(progress["extension"])
        self.assertEqual(progress["path"], "")
        return download

    def test_a_window_continues_the_authenticated_response_without_replaying_it(self):
        host = self.host()
        download = self.start_window_save(host, "/protected")
        # Process a different tab's cancellation and a duplicated answer before
        # letting the server send the rest. Neither may change the transfer.
        host.send(op="download_cancel", tab=1, id=download)
        host.send(op="download_answer", tab=2, id=download, allow=True)
        host.send(op="navigation_history", tab=2, request_id=9, direction="back")
        host.until(lambda e: e["event"] == "navigation_history" and e["tab"] == 2)
        self.server.finish.set()
        done = host.until(
            lambda e: e["event"] == "download" and e["id"] == download
            and e["state"] != "progress"
        )
        self.assertEqual((done["tab"], done["state"]), (2, "complete"), done)
        self.assertTrue(done["approved"])
        self.assertFalse(done["extension"])
        self.assertEqual(self.server.requests, ["session=abc"])
        self.assertFalse(any(e["event"] == "download_request" for e in host.seen))
        self.assertFalse(any("cookies" in e for e in host.seen if e["event"] == "download"))
        saved = Path(done["path"])
        self.assertEqual(saved.parent.parent, Path(self.downloads.name))
        self.assertRegex(saved.parent.name, r"^tilo-download-[a-zA-Z0-9]{6}$")
        self.assertEqual(saved.parent.stat().st_mode & 0o077, 0)
        self.assertEqual(saved.name, "lifetime.txt")
        self.assertEqual(saved.name, done["name"])
        self.assertEqual(saved.read_bytes(), PAYLOAD)
        # A window may already be copying the file to the chosen destination
        # when the host ends. The open file remains readable after unlink.
        with saved.open("rb") as opened:
            host.close()
            self.assertEqual(opened.read(), PAYLOAD)
        self.assertEqual(list(Path(self.downloads.name).iterdir()), [])

    def test_only_the_owner_can_cancel_an_approved_window_transfer(self):
        host = self.host()
        download = self.start_window_save(host, "/slow")
        host.send(op="download_cancel", tab=2, id=download)
        host.send(op="navigation_history", tab=2, request_id=9, direction="back")

        def cancelled_or_processed(event):
            if event["event"] == "navigation_history" and event["tab"] == 2:
                self.server.finish.set()
            return (
                event["event"] == "download" and event["id"] == download
                and event["state"] != "progress"
            )

        cancelled = host.until(cancelled_or_processed)
        self.server.finish.set()
        self.assertEqual((cancelled["tab"], cancelled["state"]), (2, "cancelled"))
        self.assertTrue(cancelled["approved"])
        self.assertEqual(cancelled["path"], "")
        self.assertFalse(any(e["event"] == "download_request" for e in host.seen))
        self.assertEqual(list(Path(self.downloads.name).iterdir()), [])

    def test_an_agent_hold_cannot_be_switched_to_the_persons_save(self):
        host = self.host()
        host.send(op="hold_departures", tab=1)
        host.send(op="download_start", tab=1, url=self.origin + "/file?case=held")
        prompt = host.until(lambda e: e["event"] == "download_prompt")
        host.send(op="download_answer", tab=1, id=prompt["id"], allow=True, save_in_chromium=True)
        cancelled = host.until(
            lambda e: e["event"] == "download" and e["id"] == prompt["id"]
        )
        self.assertEqual((cancelled["tab"], cancelled["state"]), (1, "cancelled"))
        self.assertFalse(cancelled["approved"])
        host.settle()
        self.assertFalse(any(e["event"] == "download_request" for e in host.seen))
        self.assertEqual(list(Path(self.downloads.name).iterdir()), [])

    def test_shutdown_cleans_an_unfinished_window_transfer_only(self):
        host = self.host()
        root = Path(self.downloads.name)
        other = root / "tilo-download-abcdef"
        other.mkdir()
        (other / "lifetime.txt").write_bytes(b"another window")
        self.start_window_save(host, "/slow")
        host.close()
        self.assertEqual(list(root.iterdir()), [other])
        self.assertEqual((other / "lifetime.txt").read_bytes(), b"another window")

    @staticmethod
    def ended(host, download_id):
        """Its offer ended, also when that was told while the test waited for another event."""

        def cancelled(event):
            return (
                event["event"] == "download"
                and event["id"] == download_id
                and event["state"] == "cancelled"
            )

        if not any(cancelled(event) for event in host.seen):
            host.until(cancelled)

    def test_a_saved_download_goes_to_its_tab_with_the_sites_cookies(self):
        host = self.host()
        host.send(op="create_tab", tab=2)
        host.until(lambda event: event["event"] == "tab_ready" and event.get("tab") == 2)
        host.send(op="navigate", tab=2, url=self.origin + "/signed-in")
        host.until(lambda event: event["event"] == "loaded" and event.get("tab") == 2)

        host.send(op="navigate", tab=2, url=self.origin + "/file?case=saved")
        prompt = host.until(lambda event: event["event"] == "download_prompt")
        self.assertEqual(prompt["tab"], 2)
        # The same profile also has a first tab. Its answer cannot cancel the second
        # tab's pending download, even when it knows the download number.
        host.send(op="download_answer", tab=1, id=prompt["id"], allow=False)
        host.send(op="download_answer", tab=2, id=prompt["id"], allow=True)
        handed = host.until(lambda event: event["event"] == "download_request")

        self.assertEqual(handed["tab"], 2, "only the tab that offered it hears its cookies")
        self.assertEqual(handed["id"], prompt["id"])
        self.assertEqual(handed["url"], self.origin + "/file?case=saved")
        self.assertEqual(handed["name"], "lifetime.txt")
        self.assertIn("session=abc", handed["cookies"], "HttpOnly cookies go with the download")
        self.assertEqual(handed["referrer"], self.origin + "/signed-in")
        self.assertFalse(handed["again"], "the page offered it")
        self.ended(host, prompt["id"])
        self.assertTrue(all(event.get("tab") == 2 for event in host.seen
                            if event.get("event") == "download" and event["id"] == prompt["id"]))
        host.settle(1)
        self.assertEqual(list(Path(self.downloads.name).rglob("*")), [], "the engine saved nothing")

    def test_a_retried_download_is_handed_the_sites_cookies_again(self):
        host = self.host()
        host.send(op="create_tab", tab=2)
        host.until(lambda event: event["event"] == "tab_ready" and event.get("tab") == 2)
        host.send(op="navigate", tab=2, url=self.origin + "/signed-in")
        host.until(lambda event: event["event"] == "loaded" and event.get("tab") == 2)

        host.send(op="download_request", tab=2, id=7, url=self.origin + "/file?case=retried")
        handed = host.until(lambda event: event["event"] == "download_request")
        self.assertEqual((handed["tab"], handed["id"], handed["again"]), (2, 7, True))
        self.assertEqual(handed["url"], self.origin + "/file?case=retried")
        self.assertIn("session=abc", handed["cookies"], "a retry is as signed in as the page")
        self.assertEqual(handed["referrer"], self.origin + "/signed-in")
        self.assertFalse(
            any(event.get("event") == "download_prompt" for event in host.seen),
            "nothing is fetched and nobody is asked: the Browser's job fetches it",
        )

    def test_a_download_turned_down_is_handed_to_nobody(self):
        host = self.host()
        host.send(op="download_start", url=self.origin + "/file?case=declined")
        prompt = host.until(lambda event: event["event"] == "download_prompt")
        host.send(op="download_answer", id=prompt["id"], allow=False, save_in_chromium=True)
        self.ended(host, prompt["id"])
        host.settle(1)
        self.assertFalse(any(event.get("event") == "download_request" for event in host.seen))
        self.assertFalse(any(e["approved"] for e in host.seen if e["event"] == "download"))
        self.assertEqual(list(Path(self.downloads.name).iterdir()), [])

    def test_closing_a_tab_ends_the_download_it_offered(self):
        host = self.host()
        host.send(op="navigate", tab=1, url=self.origin + "/file?case=pending")
        pending = host.until(lambda event: event["event"] == "download_prompt")
        host.send(op="create_tab", tab=3)
        host.until(lambda event: event["event"] == "tab_ready" and event.get("tab") == 3)
        host.send(op="try_close_tab", tab=1)
        self.ended(host, pending["id"])
        host.until(lambda event: event["event"] == "closed" and event.get("tab") == 1)


if __name__ == "__main__":
    unittest.main(verbosity=2)
