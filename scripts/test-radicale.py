"""Optional DAV interop test inside the isolated session of test-keyring.sh."""
import base64
import http.client
import os
from pathlib import Path
import ssl
import subprocess
import sys
import threading
from wsgiref.simple_server import make_server

from radicale import Application, config

assert os.environ["RUSTBIRD_TEST_VAULT"] == "isolated"
tmp = Path(os.environ["HOME"])
cert = tmp / "local.pem"
context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
context.load_cert_chain(cert, tmp / "local.key")
accounts = tmp / "users"
accounts.write_text("contacts:local-contacts\ncalendar:local-calendar\n")
configuration = config.load([])
configuration.update({
    "auth": {"type": "htpasswd", "htpasswd_filename": str(accounts), "htpasswd_encryption": "plain"},
    "storage": {"filesystem_folder": str(tmp / "store")},
    "rights": {"type": "owner_only"},
})
server = make_server("127.0.0.1", 0, Application(configuration))
server.socket = context.wrap_socket(server.socket, server_side=True)
threading.Thread(target=server.serve_forever, daemon=True).start()


def request(kind, verb, name="", content="", mime="application/xml"):
    creds = base64.b64encode(f"{kind}:local-{kind}".encode()).decode()
    conn = http.client.HTTPSConnection("127.0.0.1", server.server_port, timeout=5,
                                       context=ssl.create_default_context(cafile=str(cert)))
    conn.request(verb, f"/{kind}/book/{name}", content.encode(),
                 {"Authorization": f"Basic {creds}", "Content-Type": mime, "Depth": "1"})
    response = conn.getresponse()
    content = response.read().decode()
    conn.close()
    assert 200 <= response.status < 300, (response.status, content)
    return content


try:
    for kind, ns, tag in [("contacts", "carddav", "addressbook"), ("calendar", "caldav", "calendar")]:
        request(kind, "MKCOL", content=(
            f'<D:mkcol xmlns:D="DAV:" xmlns:C="urn:ietf:params:xml:ns:{ns}"><D:set>'
            f'<D:prop><D:resourcetype><D:collection/><C:{tag}/></D:resourcetype></D:prop>'
            '</D:set></D:mkcol>'))
    request("contacts", "PUT", "contact.vcf",
            "BEGIN:VCARD\r\nVERSION:3.0\r\nUID:ana\r\nN:Ana;;;;\r\nFN:Ana\r\n"
            "EMAIL:ana@example.org\r\nX-KEEP:original\r\nEND:VCARD\r\n", "text/vcard")
    request("calendar", "PUT", "event.ics",
            "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//Test//ES\r\nBEGIN:VEVENT\r\nUID:remote\r\n"
            "DTSTAMP:20280101T120000Z\r\nDTSTART:20280228T090000Z\r\nDTEND:20280228T100000Z\r\n"
            "SUMMARY:Agenda\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n", "text/calendar")
    subprocess.run([sys.argv[1], "--ignored", "--exact", "desktop::dav_e2e::isolated_dav"],
                   env=dict(os.environ, SSL_CERT_FILE=str(cert), RUSTBIRD_RADICALE="1",
                            RUSTBIRD_DAV_PORT=str(server.server_port), QT_QPA_PLATFORM="offscreen"),
                   check=True, timeout=20)
    card = request("contacts", "GET", "contact.vcf")
    assert "FN:María" in card and "X-KEEP:original" in card
    listing = request("calendar", "PROPFIND", content=(
        '<D:propfind xmlns:D="DAV:"><D:prop><D:getetag/></D:prop></D:propfind>'))
    assert "event.ics" in listing and listing.count(".ics") == 1
    print("Radicale HTTPS verified")
finally:
    server.shutdown()
    server.server_close()
