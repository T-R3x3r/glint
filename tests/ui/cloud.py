"""A server on this computer that behaves like the clouds. It is strict: a request that the real
cloud would refuse gets an error here also.

    python cloud.py <port> <folder>

The first part of a path is the name of the original server. The folder receives the uploaded files
and `requests.txt`, which marks a wrong request with BAD. `/control?expire=1` ends the access tokens,
`revoke=1` ends the sign-ins, `team=1` forbids links for everyone, `full=1` fills the drives, and
`slow=0.2` is the time in seconds for 8 MB of a long upload.
"""

import base64, hashlib, json, os, re, sys, threading, time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from urllib.parse import parse_qs, quote, unquote, urlsplit

PORT, OUT = int(sys.argv[1]), sys.argv[2]
LOCK = threading.RLock()
MODE = {"expire": 0, "revoke": 0, "team": 0, "full": 0, "slow": 0, "busy": 0}
CODES, ACCESS, REFRESH, FILES, SESSIONS, SHARES, LOGINS = {}, set(), {}, {}, {}, {}, {}
COUNT = [0]

IDS = {"dropbox": "dbx-key", "onedrive": "ms-id", "google": "g-id"}
SCOPES = {
    "dropbox": {"account_info.read", "files.content.write", "sharing.read", "sharing.write"},
    "onedrive": {"offline_access", "Files.ReadWrite", "openid", "email"},
    "google": {"https://www.googleapis.com/auth/drive.file"},
}


class Wrong(Exception):
    def __init__(self, status, body):
        self.status, self.body = status, body


def new(prefix):
    with LOCK:
        COUNT[0] += 1
        return f"{prefix}{COUNT[0]}"


def need(ok, text, status=400):
    if not ok:
        raise Wrong(status, {"error": {"code": "badRequest", "message": "TEST SERVER: " + text}, "bad": True})


def put_file(cloud, name, data, folder="", rename=True):
    """Stores a new file. Another file with the name makes a number necessary."""
    stem, dot, ext = name.rpartition(".")
    n, names = 1, {f["name"] for f in FILES.values() if f["cloud"] == cloud and f["folder"] == folder}
    final = name
    while final in names:
        need(rename, "the name exists", 412)
        n += 1
        final = f"{stem} ({n}){dot}{ext}"
    key = ("id:" if cloud == "dropbox" else "F") + new("x") + "!1"
    FILES[key] = {"cloud": cloud, "name": final, "folder": folder, "data": data, "links": []}
    return key


class Server(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, *_):
        pass

    def answer(self, status, body=b"", kind="application/json", head=()):
        if not isinstance(body, (bytes, str)):
            body = json.dumps(body)
        body = body.encode() if isinstance(body, str) else body
        self.send_response(status)
        for k, v in head:
            self.send_header(k, v)
        self.send_header("Content-Type", kind)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def read_all(self, n):
        data = bytearray()
        while len(data) < n:
            part = self.rfile.read(min(n - len(data), 1 << 20))
            if not part:
                raise ConnectionResetError
            data += part
            start = time.monotonic()
            # `slow=0` also releases an upload that waits at this moment.
            while n > 10_000 and time.monotonic() - start < MODE["slow"] / 8:
                time.sleep(0.02)
        return bytes(data)

    def handle_all(self):
        n = int(self.headers.get("Content-Length") or 0)
        self.data = self.read_all(n)
        u = urlsplit(self.path)
        self.q = {k: v[0] for k, v in parse_qs(u.query, keep_blank_values=True).items()}
        _, host, path = (u.path + "/").split("/", 2)
        path = "/" + path[:-1]
        status, bad = 0, False
        try:
            if host == "control":
                for k, v in self.q.items():
                    MODE[k] = float(v)
                    if k == "expire":
                        ACCESS.clear()
                    if k == "revoke":
                        ACCESS.clear(), REFRESH.clear(), LOGINS.clear()
                return self.answer(200, {})
            if MODE["busy"] > 0 and self.command in ("PUT", "POST") and "token" not in path:
                MODE["busy"] -= 1
                status = 429
                return self.answer(429, {"error_summary": "too_many_requests/"}, head=[("Retry-After", "0.3")])
            with LOCK:
                r = self.route(host, path)
            status = r[0]
            self.answer(*r[:1], *r[1:])
        except Wrong as e:
            status, bad = e.status, "bad" in e.body
            self.answer(e.status, e.body)
        finally:
            with LOCK, open(os.path.join(OUT, "requests.txt"), "a", encoding="utf-8") as f:
                f.write(f"{status} {self.command} {host}{path} {len(self.data)}\n")
                if bad:
                    f.write(f"BAD {self.path} {dict(self.headers)} {self.data[:300]}\n")

    do_GET = do_POST = do_PUT = do_DELETE = do_PATCH = do_PROPFIND = do_MKCOL = handle_all

    def json(self):
        need((self.headers.get("Content-Type") or "").startswith("application/json"), "no JSON type")
        return json.loads(self.data)

    def form(self):
        need(self.headers.get("Content-Type") == "application/x-www-form-urlencoded", "no form")
        return {k: v[0] for k, v in parse_qs(self.data.decode(), keep_blank_values=True).items()}

    def user(self, cloud):
        a = self.headers.get("Authorization") or ""
        if not a.startswith("Bearer ") or (cloud, a[7:]) not in ACCESS:
            raise Wrong(401, {"error_summary": "expired_access_token/", "error": {"code": "InvalidAuthenticationToken", "message": "x"}})

    def route(self, host, path):
        for h, f in {
            "www.dropbox.com": self.dropbox_page, "api.dropboxapi.com": self.dropbox, "content.dropboxapi.com": self.dropbox,
            "login.microsoftonline.com": self.microsoft_page, "graph.microsoft.com": self.graph, "up.onedrive.test": self.graph_part,
            "accounts.google.com": self.google_page, "oauth2.googleapis.com": self.google_token, "www.googleapis.com": self.google,
            "cloud.test": self.nextcloud,
        }.items():
            if h == host:
                return f(path)
        need(False, "unknown server " + host)

    # --- Sign-in ---

    def page(self, cloud, back, extra):
        q = self.q
        need(self.command == "GET", "the page needs GET")
        need(q.get("client_id") == IDS[cloud], "client_id")
        need(q.get("response_type") == "code" and q.get("code_challenge_method") == "S256", "PKCE")
        need(len(q.get("code_challenge", "")) == 43, "code_challenge")
        need(re.fullmatch(back, q.get("redirect_uri", "")), "redirect_uri " + q.get("redirect_uri", ""))
        need(SCOPES[cloud] <= set(q.get("scope", "").split()), "scope")
        need(len(q.get("state", "")) > 30, "state")
        need(all(q.get(k) == v for k, v in extra.items()), "parameters")
        code = new("code/+")
        CODES[code] = (cloud, q["code_challenge"], q["redirect_uri"])
        end = "error=access_denied&error_description=No" if MODE.pop("deny", 0) else "code=" + quote(code, safe="")
        return 302, b"", "text/plain", [("Location", f"{q['redirect_uri']}?{end}&state={quote(q['state'])}")]

    def token(self, cloud, more, renew, secret=None):
        f = self.form()
        need(self.command == "POST" and not self.headers.get("Authorization"), "token request")
        need(f.get("client_id") == IDS[cloud], "client_id")
        need(f.get("client_secret") == secret, "client_secret")
        if f.get("grant_type") == "authorization_code":
            c = CODES.pop(f.get("code"), None)
            need(c and c[0] == cloud, "code")
            d = base64.urlsafe_b64encode(hashlib.sha256(f.get("code_verifier", "").encode()).digest()).rstrip(b"=").decode()
            need(d == c[1], "code_verifier")
            need(f.get("redirect_uri") == c[2], "redirect_uri")
            r = new("refresh")
            REFRESH[r] = cloud
        else:
            need(f.get("grant_type") == "refresh_token", "grant_type")
            r = f.get("refresh_token")
            if REFRESH.get(r) != cloud:
                raise Wrong(400, {"error": "invalid_grant", "error_description": "The sign-in is not valid.\r\nTrace ID: 1"})
            if renew:
                del REFRESH[r]
                r = new("refresh")
                REFRESH[r] = cloud
            elif cloud != "onedrive":
                r = None
        a = new("access")
        ACCESS.add((cloud, a))
        v = {"access_token": a, "token_type": "bearer", "expires_in": 3600, **more}
        return 200, {**v, "refresh_token": r} if r else v

    # --- Dropbox ---

    def dropbox_page(self, path):
        need(path == "/oauth2/authorize", "path")
        return self.page("dropbox", r"http://localhost:47815/", {"token_access_type": "offline"})

    def dropbox(self, path):
        if path == "/oauth2/token":
            return self.token("dropbox", {}, False)
        self.user("dropbox")
        need(self.command == "POST" and path.startswith("/2/"), "path")
        what = path[3:]
        if what.startswith("files/upload"):
            need(self.headers.get("Content-Type") == "application/octet-stream", "type of the data")
            raw = self.headers.get("Dropbox-API-Arg")
            need(raw and raw.isascii(), "Dropbox-API-Arg")
            arg = json.loads(raw)
            if MODE["full"]:
                raise Wrong(409, {"error_summary": "path/insufficient_space/..", "error": {".tag": "path"}})
            if what == "files/upload":
                need(len(self.data) <= 150 << 20, "size")
                return self.commit(arg, self.data)
            if what == "files/upload_session/start":
                s = new("session")
                SESSIONS[s] = bytearray(self.data)
                return 200, {"session_id": s}
            c = arg["cursor"]
            have = SESSIONS[c["session_id"]]
            if c["offset"] != len(have):
                raise Wrong(409, {"error_summary": "incorrect_offset/"})
            have += self.data
            if what == "files/upload_session/append_v2":
                return 200, "null"
            need(what == "files/upload_session/finish", "path")
            return self.commit(arg["commit"], bytes(have))
        if what in ("users/get_current_account", "auth/token/revoke"):
            need(not self.data and not self.headers.get("Content-Type"), "a request without data has no type")
            if what.startswith("auth"):
                MODE["revoked"] = 1
                return 200, "null"
            return 200, {"email": "ann@example.com", "name": {"display_name": "Ann"}}
        arg = self.json()
        f = FILES.get(arg.get("path"))
        if not f:
            raise Wrong(409, {"error_summary": "path/not_found/..", "error": {".tag": "path"}})
        if what == "files/delete_v2":
            del FILES[arg["path"]]
            return 200, {"metadata": {}}
        rule = {"resolved_visibility": {".tag": "team_only" if MODE["team"] else "public"}}
        if what == "sharing/create_shared_link_with_settings":
            if f["links"]:
                raise Wrong(409, {"error_summary": "shared_link_already_exists/.."})
            f["links"].append(f"https://www.dropbox.com/scl/fi/{new('k')}/{quote(f['name'])}?rlkey=abc123def456&dl=0")
            return 200, {"url": f["links"][0], "link_permissions": rule}
        need(what == "sharing/list_shared_links" and arg.get("direct_only") is True, "path " + what)
        return 200, {"links": [{"url": u, "link_permissions": rule} for u in f["links"]], "has_more": False}

    def commit(self, arg, data):
        path = arg["path"]
        if arg.get("mode") == "overwrite":
            if path not in FILES:
                raise Wrong(409, {"error_summary": "path/not_found/.."})
            FILES[path]["data"] = data
            key = path
        else:
            need(re.fullmatch(r"/[^/]+", path) and arg.get("mode") == "add" and arg.get("autorename") is True, "commit")
            key = put_file("dropbox", path[1:], data)
        self.keep(key)
        return 200, {"id": key, "name": FILES[key]["name"], "path_lower": "/" + FILES[key]["name"].lower()}

    def keep(self, key):
        f = FILES[key]
        os.makedirs(os.path.join(OUT, f["cloud"]), exist_ok=True)
        with open(os.path.join(OUT, f["cloud"], f["name"]), "wb") as o:
            o.write(f["data"])

    # --- OneDrive ---

    def microsoft_page(self, path):
        if path == "/common/oauth2/v2.0/token":
            who = base64.urlsafe_b64encode(json.dumps({"email": "ann@outlook.example"}).encode()).rstrip(b"=").decode()
            return self.token("onedrive", {"id_token": f"a.{who}.b"}, True)
        need(path == "/common/oauth2/v2.0/authorize", "path")
        return self.page("onedrive", r"http://localhost:\d+", {})

    def graph(self, path):
        self.user("onedrive")
        need(path.startswith("/v1.0/me/drive/"), "path")
        what = unquote(path[len("/v1.0/me/drive/"):])
        rule = self.q.get("@microsoft.graph.conflictBehavior")
        if what == "root/children":
            v = self.json()
            need(v == {"name": "Glint", "folder": {}, "@microsoft.graph.conflictBehavior": "fail"}, "folder")
            if "onedrive-folder" in MODE:
                raise Wrong(409, {"error": {"code": "nameAlreadyExists", "message": "x"}})
            MODE["onedrive-folder"] = 1
            return 201, {"id": "folder"}
        m = re.fullmatch(r"root:/Glint/([^/]+):/(content|createUploadSession)", what)
        if m:
            if "onedrive-folder" not in MODE:
                raise Wrong(404, {"error": {"code": "itemNotFound", "message": "Item not found"}})
            name, what, key = m[1], m[2], None
        else:
            m = re.fullmatch(r"items/([^/]+)(?:/(\w+))?", what)
            need(m, "path " + what)
            key, what = m[1], m[2]
            if key not in FILES:
                raise Wrong(404, {"error": {"code": "itemNotFound", "message": "Item not found"}})
            name = FILES[key]["name"]
        if what is None:
            need(self.command == "DELETE", "method")
            del FILES[key]
            return 204, b""
        if what == "createLink":
            v = self.json()
            need(v.get("type") == "view" and v.get("scope") in ("anonymous", "organization"), "createLink")
            if MODE["team"] and v["scope"] == "anonymous":
                raise Wrong(403, {"error": {"code": "accessDenied", "message": "Sharing for everyone is disabled."}})
            return 201, {"link": {"webUrl": f"https://1drv.ms/{'i' if v['scope'] == 'anonymous' else 'org'}/c/{key[:4]}/{quote(name)}", **v}}
        if MODE["full"]:
            raise Wrong(507, {"error": {"code": "insufficientStorage", "message": "Quota"}})
        if what == "content":
            need(self.command == "PUT" and rule == ("replace" if key else "rename"), "content " + str(rule))
            return self.item(key, name, self.data)
        rule = self.json()["item"]["@microsoft.graph.conflictBehavior"]
        need(self.command == "POST" and rule == ("replace" if key else "rename"), "session")
        s = new("part")
        SESSIONS[s] = (key, name, bytearray())
        return 200, {"uploadUrl": f"https://up.onedrive.test/{s}?sig=a%2Bb"}

    def graph_part(self, path):
        s = path[1:]
        need(not self.headers.get("Authorization"), "the address has its own key")
        need(self.q.get("sig") == "a+b", "sig")
        if self.command == "DELETE":
            SESSIONS.pop(s, None)
            return 204, b""
        key, name, have = SESSIONS[s]
        a, b, n = map(int, re.fullmatch(r"bytes (\d+)-(\d+)/(\d+)", self.headers["Content-Range"]).groups())
        need(a == len(have) and b - a + 1 == len(self.data) and len(self.data) <= 60 << 20, "Content-Range")
        have += self.data
        if len(have) < n:
            need(len(self.data) % (320 << 10) == 0, "size of a part")
            return 202, {"nextExpectedRanges": [f"{len(have)}-"]}
        return self.item(key, name, bytes(have))

    def item(self, key, name, data):
        status = 200 if key else 201
        if key:
            FILES[key]["data"] = data
        else:
            key = put_file("onedrive", name, data)
        self.keep(key)
        return status, {"id": key, "name": FILES[key]["name"], "webUrl": "https://private.example"}

    # --- Google Drive ---

    def google_page(self, path):
        need(path == "/o/oauth2/v2/auth", "path")
        return self.page("google", r"http://127\.0\.0\.1:\d+", {"access_type": "offline", "prompt": "consent"})

    def google_token(self, path):
        if path == "/revoke":
            if REFRESH.pop(self.form().get("token"), None) != "google":
                raise Wrong(400, {"error": "invalid_token"})
            MODE["revoked"] = 1
            return 200, {}
        need(path == "/token", "path")
        return self.token("google", {}, False, "g-secret")

    def google(self, path):
        self.user("google")
        if path == "/drive/v3/about":
            need(self.q.get("fields") == "user", "about needs fields")
            return 200, {"user": {"displayName": "Ann", "emailAddress": "ann@gmail.example"}}
        if path == "/drive/v3/files":
            if self.command == "GET":
                need("trashed = false" in self.q.get("q", "") and "name = 'Glint'" in self.q["q"], "q")
                return 200, {"files": [{"id": "folder"}] if "google-folder" in MODE else []}
            need(self.json() == {"name": "Glint", "mimeType": "application/vnd.google-apps.folder"}, "folder")
            MODE["google-folder"] = 1
            return 200, {"id": "folder"}
        m = re.fullmatch(r"/drive/v3/files/([^/]+)(/permissions)?", path)
        if m:
            key = unquote(m[1])
            if key not in FILES:
                raise Wrong(404, {"error": {"code": 404, "message": "File not found", "errors": [{"reason": "notFound"}]}})
            if m[2]:
                need(self.command == "POST" and self.json() == {"role": "reader", "type": "anyone"}, "permission")
                FILES[key]["links"].append("anyone")
                return 200, {"id": "anyoneWithLink"}
            need(self.command == "PATCH" and self.json() == {"trashed": True}, "method")
            del FILES[key]
            return 200, {"id": key}
        m = re.fullmatch(r"/upload/drive/v3/files(?:/([^/]+))?", path)
        need(m, "path " + path)
        key = m[1] and unquote(m[1])
        if key and key not in FILES:
            raise Wrong(404, {"error": {"code": 404, "message": "File not found", "errors": [{"reason": "notFound"}]}})
        if self.command == "PUT":
            s = self.q.get("upload_id")
            about, size, have = SESSIONS[s]
            a, b, n = map(int, re.fullmatch(r"bytes (\d+)-(\d+)/(\d+)", self.headers["Content-Range"]).groups())
            need(a == len(have) and n == size and b - a + 1 == len(self.data), "Content-Range")
            have += self.data
            if len(have) < n:
                need(len(self.data) % (256 << 10) == 0, "size of a part")
                return 308, b"", "text/plain", [("Range", f"bytes=0-{len(have) - 1}")]
            return self.drive_file(key or about.get("key"), about, bytes(have))
        need(self.command == ("PATCH" if key else "POST"), "method")
        need(self.q.get("fields") == "id,webViewLink", "fields")
        if MODE["full"]:
            raise Wrong(403, {"error": {"code": 403, "message": "The quota is used.", "errors": [{"reason": "storageQuotaExceeded"}]}})
        if self.q.get("uploadType") == "resumable":
            about = self.json()
            s = new("up")
            SESSIONS[s] = ({**about, "key": key}, int(self.headers["X-Upload-Content-Length"]), bytearray())
            return 200, b"", "text/plain", [("Location", f"https://www.googleapis.com/upload/drive/v3/files?uploadType=resumable&upload_id={s}")]
        need(self.q.get("uploadType") == "multipart" and len(self.data) < 5 << 20, "uploadType")
        edge = re.fullmatch(r"multipart/related; boundary=([\w-]+)", self.headers["Content-Type"])[1].encode()
        parts = self.data.split(b"--" + edge)
        need(len(parts) == 4 and parts[3].strip() == b"--", "parts")
        head, about = parts[1].split(b"\r\n\r\n", 1)
        need(b"application/json" in head, "first part")
        head, data = parts[2].split(b"\r\n\r\n", 1)
        need(b"image/" in head or b"video/" in head, "second part")
        return self.drive_file(key, json.loads(about), data[:-2])

    def drive_file(self, key, about, data):
        if key:
            FILES[key]["data"] = data
        else:
            need(about.get("parents") == ["folder"], "parents")
            key = put_file("google", about["name"], data)
        self.keep(key)
        return 200, {"id": key, "webViewLink": f"https://drive.google.com/file/d/{quote(key)}/view?usp=drivesdk"}

    # --- Nextcloud ---

    def nextcloud(self, path):
        if path == "/index.php/login/v2":
            need(self.command == "POST", "method")
            return 200, {"poll": {"token": "poll1", "endpoint": "https://cloud.test/index.php/login/v2/poll"}, "login": "https://cloud.test/index.php/login/v2/flow/a1"}
        if path == "/index.php/login/v2/flow/a1":
            MODE["permitted"] = 1
            return 200, "ok", "text/plain"
        if path == "/index.php/login/v2/poll":
            need(self.form().get("token") == "poll1", "token")
            if "permitted" not in MODE:
                raise Wrong(404, [])
            LOGINS["ann b"] = "app-pass"
            return 200, {"server": "http://cloud.test/", "loginName": "ann b", "appPassword": "app-pass"}
        a = self.headers.get("Authorization") or ""
        user, _, word = base64.b64decode(a[6:]).decode().partition(":") if a.startswith("Basic ") else ("", "", "")
        if not user or LOGINS.get(user) != word:
            raise Wrong(401, {})
        if path == "/ocs/v2.php/core/apppassword":
            need(self.command == "DELETE" and self.headers.get("OCS-APIRequest") == "true", "OCS")
            MODE["revoked"] = 1
            LOGINS.clear()
            return 200, {}
        if path == "/ocs/v2.php/apps/files_sharing/api/v1/shares":
            f = self.form()
            need(self.headers.get("OCS-APIRequest") == "true" and self.q.get("format") == "json", "OCS")
            need(f.get("shareType") == "3" and f.get("permissions") == "1", "share")
            need(self.find(f["path"]), "the file does not exist", 404)
            if MODE["team"]:
                raise Wrong(403, {"ocs": {"meta": {"status": "failure", "statuscode": 403, "message": "Public link sharing is disabled"}, "data": []}})
            return 200, {"ocs": {"meta": {"statuscode": 200}, "data": {"token": "tok", "url": f"https://cloud.test/s/{new('s')}"}}}
        base = "/remote.php/dav/files/ann%20b/"
        need(path.startswith(base), "path " + path)
        name = "/" + unquote(path[len(base):])
        if self.command == "MKCOL":
            status = 405 if "nc-folder" in MODE else 201
            MODE["nc-folder"] = 1
            return status, b""
        key = self.find(name)
        if self.command == "PUT":
            if "nc-folder" not in MODE:
                raise Wrong(409, b"<d:error/>".decode())
            if MODE["full"]:
                raise Wrong(507, "<d:error/>")
            if key:
                need(self.headers.get("If-None-Match") != "*", "exists", 412)
                FILES[key]["data"] = self.data
            else:
                key = put_file("nextcloud", name.rsplit("/", 1)[1], self.data)
            self.keep(key)
            return 201, b""
        if not key:
            raise Wrong(404, "<d:error/>")
        if self.command == "PROPFIND":
            return 207, "<d:multistatus/>", "application/xml"
        need(self.command == "DELETE", "method")
        del FILES[key]
        return 204, b""

    def find(self, path):
        return next((k for k, f in FILES.items() if f["cloud"] == "nextcloud" and "/Glint/" + f["name"] == path), None)


os.makedirs(OUT, exist_ok=True)


class Listener(ThreadingHTTPServer):
    def handle_error(self, request, address):
        # A cancelled upload closes the connection.
        if not isinstance(sys.exc_info()[1], ConnectionError):
            super().handle_error(request, address)


Listener(("127.0.0.1", PORT), Server).serve_forever()
