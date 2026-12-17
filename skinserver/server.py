#!/usr/bin/env python3
"""Крошечный сервер скинов для shadow-launcher (только стандартная библиотека Python 3).

PUT    /skins/<ник>.png  — загрузить скин (заголовок X-Token — секрет игрока)
GET    /skins/<ник>.png  — получить скин (его запрашивает мод CustomSkinLoader)
DELETE /skins/<ник>.png  — убрать скин (нужен тот же X-Token)

Первый, кто загрузил скин под ником, становится его владельцем: сервер запоминает хеш его секрета,
и перезаписать скин с чужим секретом нельзя.
"""
import hashlib, hmac, json, os, re, struct, threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

DATA = os.environ.get("SKIN_DATA", "/data")
PORT = int(os.environ.get("PORT", "8080"))
MAX_BYTES = 64 * 1024
NICK = re.compile(r"^[A-Za-z0-9_]{3,16}$")
PATH = re.compile(r"^/skins/([A-Za-z0-9_]{3,16})\.png$")
LOCK = threading.Lock()
os.makedirs(os.path.join(DATA, "skins"), exist_ok=True)
OWNERS = os.path.join(DATA, "owners.json")


def load_owners():
    try:
        with open(OWNERS) as f:
            return json.load(f)
    except Exception:
        return {}


def valid_png(b):
    if len(b) < 33 or b[:8] != b"\x89PNG\r\n\x1a\n" or b[12:16] != b"IHDR":
        return False
    w, h = struct.unpack(">II", b[16:24])
    return w == 64 and h in (32, 64)


def digest(token):
    return hashlib.sha256(token.encode()).hexdigest()


class H(BaseHTTPRequestHandler):
    server_version = "ShadowSkins/1"

    def log_message(self, *a):
        pass

    def reply(self, code, body=b"", ctype="text/plain; charset=utf-8", extra=None):
        self.send_response(code)
        self.send_header("Content-Type", ctype)
        self.send_header("Content-Length", str(len(body)))
        for k, v in (extra or {}).items():
            self.send_header(k, v)
        self.end_headers()
        if self.command != "HEAD":
            self.wfile.write(body)

    def nick(self):
        m = PATH.match(self.path.split("?")[0])
        return m.group(1).lower() if m else None

    def do_GET(self):
        if self.path == "/health":
            return self.reply(200, b"ok")
        n = self.nick()
        if not n:
            return self.reply(404, b"not found")
        try:
            with open(os.path.join(DATA, "skins", n + ".png"), "rb") as f:
                body = f.read()
        except OSError:
            return self.reply(404, b"no skin")
        self.reply(200, body, "image/png", {"Cache-Control": "public, max-age=60"})

    do_HEAD = do_GET

    def token(self):
        t = self.headers.get("X-Token", "").strip()
        return t if 16 <= len(t) <= 128 else None

    def do_PUT(self):
        n, t = self.nick(), self.token()
        if not n or not t:
            return self.reply(400, b"bad request")
        try:
            size = int(self.headers.get("Content-Length", "0"))
        except ValueError:
            size = 0
        if size <= 0 or size > MAX_BYTES:
            return self.reply(413, b"too big")
        body = self.rfile.read(size)
        if not valid_png(body):
            return self.reply(400, b"need 64x64 or 64x32 png")
        with LOCK:
            owners = load_owners()
            d = digest(t)
            if n in owners and not hmac.compare_digest(owners[n], d):
                return self.reply(403, b"nick is taken")
            owners[n] = d
            tmp = os.path.join(DATA, "skins", n + ".tmp")
            with open(tmp, "wb") as f:
                f.write(body)
            os.replace(tmp, os.path.join(DATA, "skins", n + ".png"))
            with open(OWNERS + ".tmp", "w") as f:
                json.dump(owners, f)
            os.replace(OWNERS + ".tmp", OWNERS)
        self.reply(200, b"saved")

    def do_DELETE(self):
        n, t = self.nick(), self.token()
        if not n or not t:
            return self.reply(400, b"bad request")
        with LOCK:
            owners = load_owners()
            if n in owners and not hmac.compare_digest(owners[n], digest(t)):
                return self.reply(403, b"nick is taken")
            try:
                os.remove(os.path.join(DATA, "skins", n + ".png"))
            except OSError:
                return self.reply(404, b"no skin")
        self.reply(200, b"deleted")


if __name__ == "__main__":
    print(f"skin server on :{PORT}, data in {DATA}", flush=True)
    ThreadingHTTPServer(("0.0.0.0", PORT), H).serve_forever()
