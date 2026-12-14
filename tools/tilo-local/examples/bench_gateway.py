"""One bounded, text-only chat-completions relay for a fictional benchmark run."""

import http.client
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import re
import threading
import time


_PATH = "/v1/chat/completions"
_OPENAI = "https://api.openai.com/v1"
_MAX_BYTES = 2 * 1024 * 1024


def _json(value):
    return json.dumps(value, ensure_ascii=False, separators=(",", ":")).encode()


def _positive(value):
    return type(value) is int and value > 0


class Gateway:
    """Reserve work before starting each request, including concurrent requests.

    Reserve one token per UTF-8 byte of the serialized messages plus framing
    and the requested output allowance. Reconcile against reported usage. An
    interrupted or unmetered request consumes its whole reservation. This is a
    local work limit, not a guarantee of a provider's tokenization or billing.
    """

    def __init__(
        self,
        endpoint,
        model,
        *,
        api_key=None,
        max_requests=32,
        max_tokens=200_000,
        max_output_tokens=4096,
        timeout=120,
    ):
        if not all(map(_positive, (max_requests, max_tokens, max_output_tokens))):
            raise ValueError("The benchmark needs positive integer limits.")
        if not 0 < timeout <= 3600 or not re.fullmatch(r"[\w.:/@-]+", model, re.ASCII):
            raise ValueError("Invalid timeout or model.")
        self._cloud = endpoint == _OPENAI
        if self._cloud:
            if not isinstance(api_key, str) or not re.fullmatch(r"[!-~]+", api_key):
                raise ValueError("OpenAI requires a single nonempty API key.")
            if api_key in model:
                raise ValueError("Invalid model name.")
        else:
            match = re.fullmatch(r"http://127\.0\.0\.1:([0-9]{1,5})/v1", endpoint)
            if not match or not 1 <= int(match[1]) <= 65535 or api_key:
                raise ValueError(
                    "Use a keyless loopback model or the explicit OpenAI endpoint."
                )
            self._port = int(match[1])
        self._key = api_key
        self.model = model
        self.timeout = timeout
        self._max_requests = max_requests
        self._max_output = max_output_tokens
        self._remaining = max_tokens
        self._lock = threading.Lock()
        self._counts = dict(
            requests=0,
            denied=0,
            errors=0,
            input_tokens=0,
            output_tokens=0,
            estimated_tokens=0,
            latency_ms=0,
            in_flight=0,
        )

    def __enter__(self):
        self._server = _Server(("127.0.0.1", 0), _Handler)
        self._server.gateway = self
        self.port = self._server.server_port
        self.endpoint = f"http://127.0.0.1:{self.port}/v1"
        self._thread = threading.Thread(
            target=self._server.serve_forever,
            kwargs={"poll_interval": 0.05},
            daemon=True,
        )
        self._thread.start()
        return self

    def __exit__(self, *_):
        self._server.shutdown()
        self._server.server_close()
        self._thread.join()
        self._key = None

    def stats(self):
        with self._lock:
            return self._counts.copy()

    def _reserve(self, question):
        # Construct a fresh payload. The caller cannot add tools, media URLs,
        # credentials, multiple completions, provider options, or new headers.
        messages = question["messages"]
        if not isinstance(messages, list) or not messages:
            raise ValueError
        clean = []
        for message in messages:
            role, content = message["role"], message["content"]
            if role not in (
                "system",
                "developer",
                "user",
                "assistant",
            ) or not isinstance(content, str):
                raise ValueError
            if self._key and self._key in content:
                raise ValueError
            clean.append({"role": role, "content": content})
        stream = question.get("stream", False)
        caps = [
            question[k]
            for k in ("max_tokens", "max_completion_tokens")
            if k in question
        ]
        if type(stream) is not bool or not all(map(_positive, caps)):
            raise ValueError
        request = {"model": self.model, "messages": clean, "stream": stream}
        if question.get("response_format") == {"type": "json_object"}:
            request["response_format"] = {"type": "json_object"}
        if stream:
            request["stream_options"] = {"include_usage": True}
        if self._cloud:
            request["store"] = False
        inputs = len(_json(clean)) + 16 * (1 + len(clean))
        with self._lock:
            output = min(self._remaining - inputs, self._max_output, *caps)
            if self._counts["requests"] >= self._max_requests or output <= 0:
                return None
            self._counts["requests"] += 1
            self._counts["in_flight"] += 1
            self._remaining -= inputs + output
        request["max_completion_tokens" if self._cloud else "max_tokens"] = output
        return request, inputs + output

    def _settle(self, reservation, start, usage, failed):
        with self._lock:
            counts = self._counts
            counts["in_flight"] -= 1
            counts["latency_ms"] += round((time.monotonic() - start) * 1000)
            counts["errors"] += int(failed)
            if failed or usage is None:
                counts["estimated_tokens"] += reservation
            else:
                counts["input_tokens"] += usage["prompt_tokens"]
                counts["output_tokens"] += usage["completion_tokens"]
                self._remaining += reservation - usage["total_tokens"]

    def _connect(self):
        # http.client connects directly, without proxy discovery or redirect following.
        if self._cloud:
            return http.client.HTTPSConnection("api.openai.com", timeout=self.timeout)
        return http.client.HTTPConnection("127.0.0.1", self._port, timeout=self.timeout)


class _Server(ThreadingHTTPServer):
    daemon_threads = False

    def handle_error(self, request, client_address):
        # Exception text can include raw HTTP bytes.
        pass


def _events(response):
    if response.status != 200:
        raise ValueError
    if response.headers.get_content_type() == "application/json":
        raw = response.read(_MAX_BYTES + 1)
        if len(raw) > _MAX_BYTES:
            raise ValueError
        yield json.loads(raw)
        return
    if response.headers.get_content_type() != "text/event-stream":
        raise ValueError
    remaining = _MAX_BYTES
    while remaining > 0:
        line = response.readline(remaining + 1)
        remaining -= len(line)
        if not line or remaining < 0:
            break
        if line.startswith(b"data:"):
            data = line[5:].strip()
            if data == b"[DONE]":
                return
            yield json.loads(data)
    raise ValueError


class _Handler(BaseHTTPRequestHandler):
    timeout = 10

    def log_message(self, *args):
        pass

    def _headers(self, code, mime):
        self.send_response(code)
        self.send_header("Content-Type", mime)
        self.send_header("Connection", "close")
        self.end_headers()

    def send_error(self, code, *args):
        # Never echo the request line, headers, a provider error, or exception details.
        with self.server.gateway._lock:
            self.server.gateway._counts["denied"] += 1
        self._headers(code, "application/json")
        self.wfile.write(b'{"error":{"message":"Benchmark request refused"}}')

    def do_POST(self):
        gateway = self.server.gateway
        if self.path != _PATH or self.requestline.split()[1] != _PATH:
            return self.send_error(404)
        if (
            self.headers.get("Host") != f"127.0.0.1:{gateway.port}"
            or "Origin" in self.headers
        ):
            return self.send_error(403)
        try:
            size = int(self.headers.get("Content-Length", ""))
            if not 0 < size <= _MAX_BYTES or "Transfer-Encoding" in self.headers:
                return self.send_error(413)
            raw = self.rfile.read(size)
            if len(raw) != size:
                raise ValueError
            reserved = gateway._reserve(json.loads(raw))
        except (ValueError, TypeError, KeyError, RecursionError, OSError):
            return self.send_error(400)
        if not reserved:
            return self.send_error(429)
        request, reservation = reserved
        start = time.monotonic()
        usage = None
        failed = True
        started = False
        try:
            upstream = gateway._connect()
            try:
                headers = {"Content-Type": "application/json"}
                if gateway._cloud:
                    headers["Authorization"] = "Bearer " + gateway._key
                upstream.request("POST", _PATH, _json(request), headers)
                response = upstream.getresponse()
                pending = ""
                finish = None
                for event in _events(response):
                    if time.monotonic() - start > gateway.timeout:
                        raise TimeoutError
                    if not isinstance(event, dict) or "error" in event:
                        raise ValueError
                    if event.get("usage"):
                        inputs = event["usage"]["prompt_tokens"]
                        outputs = event["usage"]["completion_tokens"]
                        if _positive(inputs) and type(outputs) is int and outputs >= 0:
                            usage = dict(
                                prompt_tokens=inputs,
                                completion_tokens=outputs,
                                total_tokens=inputs + outputs,
                            )
                    if not event.get("choices"):
                        continue
                    (choice,) = event["choices"]
                    part = choice.get("delta", choice.get("message"))
                    if (
                        not isinstance(part, dict)
                        or part.get("tool_calls")
                        or part.get("function_call")
                    ):
                        raise ValueError
                    pending += part.get("content") or ""
                    if gateway._key and gateway._key in pending:
                        raise ValueError
                    finish = choice.get("finish_reason") or finish
                    if request["stream"]:
                        if not started:
                            self._headers(200, "text/event-stream")
                            started = True
                        # A key could straddle two deltas. Only release text that
                        # cannot still be part of one.
                        key = gateway._key or ""
                        cut = max(0, len(pending) - len(key))
                        while not key.startswith(pending[cut:]):
                            cut += 1
                        if cut:
                            self._chunk(pending[:cut])
                            pending = pending[cut:]
                if finish not in ("stop", "length", "content_filter"):
                    raise ValueError
                if request["stream"]:
                    self._chunk(pending, finish, usage)
                    self.wfile.write(b"data: [DONE]\n\n")
                else:
                    self._headers(200, "application/json")
                    started = True
                    message = {"role": "assistant", "content": pending}
                    self.wfile.write(
                        _json(
                            {
                                "choices": [
                                    {
                                        "index": 0,
                                        "message": message,
                                        "finish_reason": finish,
                                    }
                                ],
                                "usage": usage,
                            }
                        )
                    )
                failed = False
            finally:
                upstream.close()
        except (
            OSError,
            http.client.HTTPException,
            ValueError,
            TypeError,
            KeyError,
            AttributeError,
            RecursionError,
        ):
            if not started:
                self._headers(502, "application/json")
                self.wfile.write(b'{"error":{"message":"Model request failed"}}')
        finally:
            gateway._settle(reservation, start, usage, failed)

    def _chunk(self, text, finish=None, usage=None):
        delta = {"role": "assistant", "content": text}
        frame = {"choices": [{"index": 0, "delta": delta, "finish_reason": finish}]}
        if usage:
            frame["usage"] = usage
        self.wfile.write(b"data: " + _json(frame) + b"\n\n")
