"""Exercise the fictional benchmark relay against a loopback-only provider."""

import contextlib
import http.client
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import importlib.util
import io
import json
import os
from pathlib import Path
import threading
import unittest
from unittest.mock import patch


SPEC = importlib.util.spec_from_file_location(
    "bench_gateway",
    Path(__file__).resolve().parents[1] / "tilo-local/examples/bench_gateway.py",
)
gateway = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(gateway)
PATH = "/v1/chat/completions"
PROMPT = "Fictional question"
KEY = "made-up-test-word-no-account"
USAGE = {"prompt_tokens": 13, "completion_tokens": 2, "total_tokens": 15}


def answer(text="A draft"):
    return {"choices": [{"message": {"content": text}, "finish_reason": "stop"}]}


def events(*parts, done=True):
    wire = b": heartbeat\r\n\r\n"
    for part in parts:
        wire += b"data: " + json.dumps(part).encode() + b"\r\n\r\n"
    return wire + (b"data: [DONE]\r\n\r\n" if done else b"")


def delta(text, finish=None):
    return {"choices": [{"delta": {"content": text}, "finish_reason": finish}]}


class Provider(BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def do_POST(self):
        payload = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        self.server.calls.append((self.path, self.headers, payload))
        status, data = self.server.reply()
        self.send_response(status)
        if status == 302:
            self.send_header(
                "Location", f"http://127.0.0.1:{self.server.server_port}/redirected"
            )
        if isinstance(data, bytes):
            self.send_header("Content-Type", "text/event-stream")
        else:
            self.send_header("Content-Type", "application/json")
            data = json.dumps(data).encode()
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        try:
            self.wfile.write(data)
        except ConnectionError:
            # The relay intentionally closes refused responses without reading the body.
            pass


class BenchmarkGateway(unittest.TestCase):
    def setUp(self):
        self.provider = self.enterContext(
            ThreadingHTTPServer(("127.0.0.1", 0), Provider)
        )
        self.provider.calls = []
        self.provider.reply = lambda: (200, {**answer(), "usage": USAGE})
        self.local = f"http://127.0.0.1:{self.provider.server_port}/v1"
        thread = threading.Thread(
            target=self.provider.serve_forever, args=(0.05,), daemon=True
        )
        thread.start()
        self.addCleanup(thread.join)
        self.addCleanup(self.provider.shutdown)

    def relay(self, **limits):
        return self.enterContext(gateway.Gateway(self.local, "fixture", **limits))

    def cloud(self):
        # Even with a configured key, only the test's local responder can be called.
        def connect(host, timeout):
            self.assertEqual(host, "api.openai.com")
            return http.client.HTTPConnection(
                "127.0.0.1", self.provider.server_port, timeout=2
            )

        self.enterContext(patch.object(http.client, "HTTPSConnection", connect))
        return self.enterContext(
            gateway.Gateway("https://api.openai.com/v1", "gpt-6.2-sol", api_key=KEY)
        )

    def ask(self, proxy, path=PATH, headers=None, method="POST", **extra):
        request = {"messages": [{"role": "user", "content": PROMPT}], **extra}
        with contextlib.closing(
            http.client.HTTPConnection("127.0.0.1", proxy.port, timeout=4)
        ) as conn:
            conn.request(method, path, json.dumps(request), headers or {})
            response = conn.getresponse()
            return response.status, response.read()

    def test_fixed_model_no_extra_credentials_or_tools_and_no_transcript(self):
        proxy = self.relay(max_output_tokens=64)
        self.assertEqual(proxy.endpoint, f"http://127.0.0.1:{proxy.port}/v1")
        logs = io.StringIO()
        with (
            contextlib.redirect_stderr(logs),
            patch.dict(os.environ, {"HTTP_PROXY": "http://127.0.0.1:1"}),
        ):
            status, raw = self.ask(
                proxy,
                headers={"Authorization": KEY},
                model="different",
                n=12,
                api_key=KEY,
                tools=[{"name": "send_mail"}],
                max_completion_tokens=999,
            )
        self.assertEqual(status, 200)
        self.assertEqual(json.loads(raw)["choices"][0]["message"]["content"], "A draft")
        [(path, headers, body)] = self.provider.calls
        self.assertEqual(path, PATH)
        self.assertIsNone(headers.get("Authorization"))
        self.assertEqual(
            body,
            {
                "model": "fixture",
                "stream": False,
                "max_tokens": 64,
                "messages": [{"role": "user", "content": PROMPT}],
            },
        )
        stats = proxy.stats()
        self.assertEqual(
            (stats["requests"], stats["errors"], stats["in_flight"]), (1, 0, 0)
        )
        self.assertEqual((stats["input_tokens"], stats["output_tokens"]), (13, 2))
        self.assertGreaterEqual(stats["latency_ms"], 0)
        self.assertTrue(all(type(v) is int for v in stats.values()))
        self.assertEqual(logs.getvalue(), "")

    def test_structured_replies_allow_only_the_fixed_json_object_format(self):
        proxy = self.relay(max_output_tokens=64)
        fmt = {"type": "json_object"}
        self.assertEqual(self.ask(proxy, response_format=fmt)[0], 200)
        self.assertEqual(self.provider.calls[-1][2]["response_format"], fmt)
        for invalid in [dict(fmt, secret=KEY), {"type": "json_schema"}]:
            self.assertEqual(self.ask(proxy, response_format=invalid)[0], 200)
            self.assertNotIn("response_format", self.provider.calls[-1][2])

    def test_cloud_sse_reads_usage_after_final_choice(self):
        proxy = self.cloud()
        self.provider.reply = lambda: (
            200,
            events(
                delta("Crème "),
                delta("brûlée", "stop"),
                {"choices": [], "usage": USAGE},
            ),
        )
        status, body = self.ask(proxy, stream=True, max_tokens=20, temperature=1)
        self.assertEqual(status, 200)
        self.assertTrue(body.endswith(b"data: [DONE]\n\n"))
        frames = [
            json.loads(line[6:])
            for line in body.splitlines()
            if line.startswith(b"data: {")
        ]
        self.assertEqual(
            "".join(f["choices"][0]["delta"]["content"] for f in frames), "Crème brûlée"
        )
        self.assertEqual(frames[-1]["usage"], USAGE)
        self.assertNotIn(KEY.encode(), body)
        [(_, headers, payload)] = self.provider.calls
        self.assertEqual(headers["Authorization"], f"Bearer {KEY}")
        self.assertEqual(payload["stream_options"], {"include_usage": True})
        self.assertEqual(payload["max_completion_tokens"], 20)
        self.assertNotIn("reasoning_effort", payload)
        self.assertNotIn("temperature", payload)
        self.assertFalse(payload["store"])
        self.assertNotIn("max_tokens", payload)
        self.assertEqual(proxy.stats()["input_tokens"], 13)
        self.assertEqual(proxy.stats()["output_tokens"], 2)

    def test_refuses_nonlocal_or_ambiguous_routes(self):
        for endpoint in (
            "http://api.openai.com/v1",
            "https://api.openai.com/v1?key=x",
            "http://127.0.0.1:8000/v1/../v1",
            "http://localhost.example:1234/v1",
            "http://127.0.0.1:13@elsewhere.example/v1",
            "http://127.0.0.1:0/v1",
            "https://api.openai.com/v1",
        ):
            with self.subTest(endpoint=endpoint), self.assertRaises(ValueError):
                gateway.Gateway(endpoint, "fixture")
        with self.assertRaises(ValueError):
            gateway.Gateway(self.local, "fixture", api_key=KEY)
        proxy = self.relay()
        for options in (
            {"method": "GET"},
            {"path": PATH + "?query=1"},
            {"path": "/v1/models"},
            {"headers": {"Host": "other.example"}},
            {"headers": {"Origin": "https://other.example"}},
            {"max_tokens": -1},
            {"max_tokens": True},
            {"stream": "true"},
            {"messages": [{"role": "tool", "content": "a result"}]},
        ):
            self.assertGreaterEqual(self.ask(proxy, **options)[0], 400)
        self.assertFalse(self.provider.calls)
        self.assertEqual(proxy.stats()["requests"], 0)

    def test_response_redaction_no_redirects_or_tool_calls(self):
        proxy = self.cloud()
        logs = io.StringIO()
        with contextlib.redirect_stderr(logs):
            for code, content in (
                (302, {"error": KEY}),
                (401, {"error": PROMPT + KEY}),
                (200, answer(KEY)),
                (
                    200,
                    {
                        "choices": [
                            {"message": {"tool_calls": [{}]}, "finish_reason": "stop"}
                        ]
                    },
                ),
            ):
                self.provider.reply = lambda: (code, content)
                status, data = self.ask(proxy)
                self.assertEqual(status, 502)
                self.assertNotIn(KEY.encode(), data)
                self.assertNotIn(PROMPT.encode(), data)
            self.provider.reply = lambda: (
                200,
                events(delta(KEY[:10]), delta(KEY[10:], "stop")),
            )
            _, data = self.ask(proxy, stream=True)
            self.assertNotIn(KEY[:10].encode(), data)
            self.assertNotIn(b"[DONE]", data)
        self.assertEqual(logs.getvalue(), "")
        self.assertEqual(proxy.stats()["errors"], 5)
        self.assertEqual(len(self.provider.calls), 5)

    def test_concurrent_reservations_refund_only_measured_work(self):
        proxy = self.relay(max_requests=2, max_tokens=300, max_output_tokens=500)
        arrived, release = threading.Event(), threading.Event()
        original = self.provider.reply

        def wait():
            arrived.set()
            release.wait(3)
            return original()

        self.provider.reply = wait
        results = []
        thread = threading.Thread(target=lambda: results.append(self.ask(proxy)))
        thread.start()
        try:
            self.assertTrue(arrived.wait(2))
            self.assertEqual(proxy.stats()["in_flight"], 1)
            self.assertEqual(self.ask(proxy)[0], 429)
            self.assertEqual(len(self.provider.calls), 1)
        finally:
            release.set()
            thread.join()
        self.assertEqual(results[0][0], 200)
        self.assertEqual(self.ask(proxy)[0], 200)
        self.assertEqual(self.ask(proxy)[0], 429)
        self.assertEqual(proxy.stats()["requests"], 2)
        self.assertEqual(proxy.stats()["denied"], 2)
        first, second = [request["max_tokens"] for _, _, request in self.provider.calls]
        self.assertLess(first, 300)
        self.assertEqual(first - second, USAGE["total_tokens"])

    def test_unmetered_work_and_incomplete_stream_are_not_free(self):
        proxy = self.relay(max_tokens=300)
        self.provider.reply = lambda: (200, answer())
        self.assertEqual(self.ask(proxy)[0], 200)
        self.assertEqual(proxy.stats()["estimated_tokens"], 300)
        self.assertEqual(self.ask(proxy)[0], 429)
        streaming = self.relay(max_tokens=300)
        self.provider.reply = lambda: (200, events(delta("incomplete"), done=False))
        _, raw = self.ask(streaming, stream=True)
        self.assertNotIn(b"[DONE]", raw)
        self.assertEqual(streaming.stats()["errors"], 1)
        self.assertEqual(self.ask(streaming)[0], 429)


if __name__ == "__main__":
    unittest.main()
