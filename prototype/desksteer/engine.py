"""Streaming client for an OpenAI-compatible chat endpoint (standard library only).

One kept-alive connection plus a warm spare: when the loop stops reading a stream early (it has the commands it wanted),
the connection is dropped and the spare takes over without a new handshake on the next turn.

    DESKSTEER_ENDPOINT   base URL, default http://127.0.0.1:8000/v1
    DESKSTEER_MODEL      model name sent in the request (required)
    DESKSTEER_API_KEY    optional bearer token
    DESKSTEER_EXTRA_BODY optional JSON object merged into every request, for example {"reasoning_effort": "none"} to turn thinking off
"""
from __future__ import annotations

import base64
import http.client
import json
import os
import socket
import threading
import time
from urllib.parse import urlsplit

MAX_TOKENS = 300


class Engine:
    def __init__(self, endpoint: str | None = None, model: str | None = None, api_key: str | None = None):
        u = urlsplit(endpoint or os.environ.get("DESKSTEER_ENDPOINT", "http://127.0.0.1:8000/v1"))
        self.tls, self.host, self.port = u.scheme == "https", u.hostname, u.port or (443 if u.scheme == "https" else 80)
        self.path = u.path.rstrip("/") + "/chat/completions"
        self.model = model or os.environ.get("DESKSTEER_MODEL", "")
        if not self.model:
            raise SystemExit("set DESKSTEER_MODEL (or pass --model): the model name your endpoint serves")
        key = api_key or os.environ.get("DESKSTEER_API_KEY", "")
        self.headers = {"Content-Type": "application/json", **({"Authorization": f"Bearer {key}"} if key else {})}
        self.extra = json.loads(os.environ.get("DESKSTEER_EXTRA_BODY", "{}"))
        self.spare, self.reconnects, self.drops = None, 0, 0
        self.conn = self._open()
        self._warm()

    def _open(self):
        c = (http.client.HTTPSConnection if self.tls else http.client.HTTPConnection)(self.host, self.port, timeout=120)
        c.connect()
        c.sock.setsockopt(socket.IPPROTO_TCP, socket.TCP_NODELAY, 1)
        return c

    def _warm(self) -> None:
        def go():
            try:
                self.spare = self._open()
            except OSError:
                self.spare = None
        threading.Thread(target=go, daemon=True).start()

    def drop(self) -> None:
        self.drops += 1
        try:
            self.conn.close()
        except OSError:
            pass
        self.conn, self.spare = (self.spare or self._open()), None
        self._warm()

    def body(self, system: str, text: str, jpeg: bytes | None) -> bytes:
        content = ([{"type": "image_url", "image_url": {"url": "data:image/jpeg;base64," + base64.b64encode(jpeg).decode()}}] if jpeg else []) + [{"type": "text", "text": text}]
        return json.dumps({"model": self.model, "messages": [{"role": "system", "content": system}, {"role": "user", "content": content}], "stream": True,
                           "stream_options": {"include_usage": True}, "temperature": 0, "max_tokens": MAX_TOKENS, **self.extra}).encode()

    def stream(self, body: bytes):
        """yields ("delta", text), ("usage", dict), ("end", None); the caller may stop early and call drop()"""
        for attempt in (0, 1):
            try:
                self.conn.request("POST", self.path, body=body, headers=self.headers)
                r = self.conn.getresponse()
                break
            except (http.client.HTTPException, OSError):
                if attempt:
                    raise
                self.reconnects += 1
                try:
                    self.conn.close()
                except OSError:
                    pass
                self.conn = self._open()
        if r.status != 200:
            raise RuntimeError(f"endpoint HTTP {r.status}: {r.read(300)!r}")
        while True:
            ln = r.readline()
            if not ln:
                break
            if not ln.startswith(b"data:"):
                continue
            d = ln[5:].strip()
            if d == b"[DONE]":
                r.read()
                break
            j = json.loads(d)
            if j.get("usage"):
                yield "usage", j["usage"]
            for ch in j.get("choices") or []:
                t = (ch.get("delta") or {}).get("content")
                if t:
                    yield "delta", t
        yield "end", None


CUT = "cut"                          # what on_line returns for a command after which the rest of the reply is not read


def ask(eng: Engine, body: bytes, limit: int, on_line) -> dict:
    """Send one request and call on_line(line, ms) for every complete line as it arrives; stop after `limit` commands.

    on_line returns True when the line counted as a command, CUT when it counted and the reply must not be read any further
    (the connection is dropped, as at the limit). `ms` is a function giving milliseconds since the request started.
    """
    t0 = time.perf_counter()
    ms = lambda: round((time.perf_counter() - t0) * 1000, 1)  # noqa: E731
    rec = {"body_bytes": len(body), "raw": "", "lines": 0}
    buf, n, cut = "", 0, False
    for ev, v in eng.stream(body):
        if ev == "usage":
            rec["usage"] = v
        elif ev == "delta":
            rec.setdefault("first_token_ms", ms())
            rec["raw"] += v
            buf += v
            while "\n" in buf and not cut:
                ln, buf = buf.split("\n", 1)
                if ln.strip():
                    r = on_line(ln, ms)
                    n += bool(r)
                    cut = n >= limit or r == CUT
            if cut:
                break
        elif ev == "end" and buf.strip() and not cut:
            n += bool(on_line(buf, ms))
    rec["end_ms"], rec["cut"], rec["lines"] = ms(), cut, n
    if cut:
        eng.drop()
    return rec
