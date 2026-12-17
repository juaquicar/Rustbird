"""Loopback DAV server for the private session created by test-keyring.sh."""
import base64
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import os
from pathlib import Path
import ssl
import subprocess
import sys
import threading

assert os.environ["RUSTBIRD_TEST_VAULT"] == "isolated"
tmp = Path(os.environ["HOME"])
cert = tmp / "local.pem"
context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
context.load_cert_chain(cert, tmp / "local.key")
card = "/contacts/ana.vcf"
calendar = "/calendar/remote.ics"
files = {
    card: ("BEGIN:VCARD\r\nVERSION:3.0\r\nUID:ana\r\nFN:Ana\r\nEMAIL:ana@example.org\r\n"
           "PHOTO:cid:private\r\nEND:VCARD\r\n"),
    calendar: ("BEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VEVENT\r\nUID:remote\r\n"
               "DTSTAMP:20280101T120000Z\r\nDTSTART:20280228T090000Z\r\n"
               "DTEND:20280228T100000Z\r\nSUMMARY:Agenda\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n")
}
versions = {path: '"v1"' for path in files}
calls = []


class Dav(BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def request_body(self):
        kind = self.path.split('/')[1]
        assert kind in ("contacts", "calendar")
        secret = base64.b64encode(f"test:local-{kind}".encode()).decode()
        assert self.headers["Authorization"] == f"Basic {secret}"
        calls.append((self.command, self.path))
        return self.rfile.read(int(self.headers.get("Content-Length", 0))).decode()

    def reply(self, status, content=""):
        self.send_response(status)
        if self.path in versions:
            self.send_header("ETag", versions[self.path])
        self.send_header("Content-Length", str(len(content.encode())))
        self.end_headers()
        self.wfile.write(content.encode())

    def do_PROPFIND(self):
        assert self.headers["Depth"] == "1"
        assert "getetag" in self.request_body()
        kind, tag = {"contacts": ("carddav", "addressbook"),
                     "calendar": ("caldav", "calendar")}[self.path.strip("/")]

        def resource(path, props):
            return (f"<D:response><D:href>{path}</D:href><D:propstat><D:prop>{props}</D:prop>"
                    "<D:status>HTTP/1.1 200 OK</D:status></D:propstat></D:response>")

        xml = f'<D:multistatus xmlns:D="DAV:" xmlns:c="urn:ietf:params:xml:ns:{kind}">'
        xml += resource(self.path, f"<D:resourcetype><D:collection/><c:{tag}/></D:resourcetype>")
        for path, version in versions.items():
            if path.startswith(self.path):
                xml += resource(path, f"<D:resourcetype/><D:getetag>{version}</D:getetag>")
        self.reply(207, xml + "</D:multistatus>")

    def do_GET(self):
        self.request_body()
        assert self.headers["If-Match"] == versions[self.path]
        self.reply(200, files[self.path])

    def do_PUT(self):
        body = self.request_body()
        new = self.path not in files
        if new:
            assert self.path.startswith("/calendar/") and self.path.endswith(".ics")
            assert self.headers["If-None-Match"] == "*"
            assert "SUMMARY:Inicio" in body
        else:
            assert self.headers["If-Match"] == versions[self.path]
            if self.path == card:
                assert "FN:María" in body and "PHOTO:cid:private" in body
            else:
                assert "SUMMARY:Reunión" in body
        files[self.path] = body
        versions[self.path] = f'"v{len(calls)}"'
        self.reply(201 if new else 204)

    def do_DELETE(self):
        self.request_body()
        assert self.headers["If-Match"] == versions[self.path]
        assert "UID:local" in files.pop(self.path)
        del versions[self.path]
        self.reply(204)


with ThreadingHTTPServer(("127.0.0.1", 0), Dav) as server:
    server.socket = context.wrap_socket(server.socket, server_side=True)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    subprocess.run([sys.argv[1], "--ignored", "--exact", "desktop::dav_e2e::isolated_dav"],
                   env=dict(os.environ, SSL_CERT_FILE=str(cert),
                            RUSTBIRD_DAV_PORT=str(server.server_port), QT_QPA_PLATFORM="offscreen"),
                   check=True, timeout=15)
    server.shutdown()
assert set(files) == {card, calendar}
assert [verb for verb, path in calls if path == card] == ["GET", "GET", "PUT"]
assert calls.count(("GET", calendar)) == 1
assert [verb for verb, path in calls if path not in (card, calendar) and
        not path.endswith("/")] == ["PUT", "PUT", "DELETE"]
