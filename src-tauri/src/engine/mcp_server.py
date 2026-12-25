# The lab's weather MCP server. The app runs this file in an Azure Container
# App (image mcr.microsoft.com/azurelinux/base/python, standard library only)
# as `python3 -c <this file>`. It speaks MCP over streamable HTTP at /mcp with
# plain JSON replies, and has one tool, get_current_weather, which reads
# Open-Meteo (no API key; weather data by Open-Meteo.com, CC BY 4.0).
# Only the lab's Azure AI Gateway calls it: every request must carry the
# header x-me7lab-key with the key the app gave both of them.
import hmac
import importlib.util
import json
import os
import ssl
import urllib.parse
import urllib.request
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

KEY = os.environ.get("MCP_KEY", "")
PROTOCOLS = ("2025-06-18", "2025-03-26", "2024-11-05")
LIMIT = 1_000_000  # bytes in one request
# The Microsoft ME7 Lab Hydrator icon (64x64 PNG), so MCP clients that show icons
# (MCP 2025-11-25 "icons") tell this server apart from others.
ICON = {"src": "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAEAAAABACAYAAACqaXHeAAAECklEQVR42u1bT08TURCf3dYGEsUCBwJ4AKknKDRYEEyUmohGT+WmkYPfQA0fQPwABvwGHpp4pF5E4UDhIBgQa8GTQDgIwkHcBA3ERNY3S/+s7Xuvu9sttH07CWV32ld2fm/mN79dMm7IY95ATwDgaIAchvEUVDUApWySFCevCvmJApx5rcQXNrkfZwceDAGoT0nAIShnk6QYeXmmxJdihgHwBrrHQIXHUEkmwbgSX37CBcAbCHkB9mdKPs0LyoZzQ0o8pqRcsjDBo2nlvD+hd8mZw/3Rig5eB4I3cHn8vxLQCE89mgGRTJJvIDEmM0AdA+GMdDjEQevz6t9PIKJJnlY3ETkPQVj7EyYACEB8bCMAqDAgbvzSeTeIbKTtyyC4OQA4ADgAOAAIbdw2eGv4To7vy/wKbK1/Y65pbrsA7f3+HP9UZDJ97Ou8BBc7fYYvciOxBmuJr9pxz+AVqG2oMxWkfr0pAG4P383x1TfUw6vnEeaa6+EQBMlF8gBoIwDQwGUZrs0A0EfW+0wBoF9fcAm093dC9dlq6nvox/crmgMwyA5GkB0ccCqKBHsoKc7zly0JsgxruI5wwd7uj7QPz9Fv1dYJUa0z6lTvX5xeYH6uqa2Zmp3667QFgNRuv4u8yZDfUKigncCg9N/HssXpD8z37o8MU/2r8wn7dUBwsDeLHP2nns40Al4igB38OrAfAEz5jqvHfxB/4/lpGmYkjYBXOLtfsBL0JxH3l0DrS22G3g5/H8Dq+4T9JJgpA+SBSarwMU+sPqY40osoM62Zxxe2AIB2b+SBLTuIHYTVRfIBgOrQLGFaLoFsRs2+6NU8NVcMC97szfFtb2xx71ksA5APVSOo22lIvngDZvU6zGcAIRUkF5oZIR27jaU/UDAVTQkiutfCIVt3n6cE+b3fTy1TXu8vGIC5iRgVAPQXWwlmP3ug6Q8zWWhJB6C2RpLJJh2e5i5K+lM2AcvQTCZaFkJzEzPc89OSvmY5yLIOwDrT9+eTbn+o/GjSdy4aOxkAkGTM1qxVJUh7pkd79vBzd89Q77dVCdoHAF8J6gFgSV+zu19SAJhKf8bNlxUNUpYA0Fow6ggrXajsAGBL3wWw/Zlgvrswq+tQ9ExFzIkkff3Tvt9qF5K8Xd0qgPO/QQcABwAHAAcABwAxAZDgs7DRk9jdyQEjUU2Rj6erhLUoAcAjMACeqKzN1UkwK2D9z2LsyS4gj4q3+y5tLNCFL4c725tVjU215LBPjN2XXpB5oZeUucHuWMXPD2ipvxxiCKGacEXzgRZbTdjA6CyZq1PVR5WX9h9zxoFdtM8e7nx/W9XYPAuS2kpOW8p+1yXXUKrmDU+PZ7KhrwWnqyA9Pg9dpS5vM+Pznmi+8fl/JX2LL5CjvlIAAAAASUVORK5CYII=", "mimeType": "image/png", "sizes": ["64x64"]}
TOOL = {
    "name": "get_current_weather",
    "title": "Current weather",
    "icons": [ICON],
    "description": "Current temperature, humidity, wind and conditions for a city, from Open-Meteo.",
    "inputSchema": {
        "type": "object",
        "properties": {"city": {"type": "string", "description": "City name alone, for example Seoul or Seattle"}},
        "required": ["city"],
    },
}
CODES = {
    0: "clear sky", 1: "mainly clear", 2: "partly cloudy", 3: "overcast", 45: "fog", 48: "fog",
    51: "light drizzle", 53: "drizzle", 55: "heavy drizzle", 61: "light rain", 63: "rain",
    65: "heavy rain", 71: "light snow", 73: "snow", 75: "heavy snow", 80: "rain showers",
    81: "rain showers", 82: "heavy rain showers", 95: "thunderstorm", 96: "thunderstorm with hail",
    99: "thunderstorm with hail",
}
# ISRG Root X1, the root of Let's Encrypt, which issues Open-Meteo's
# certificates. SHA-256 fingerprint 96:BC:EC:06:26:49:76:F3:74:60:77:9A:CF:28:
# C5:A7:CF:E8:A3:C0:AA:E1:1A:8F:FC:EE:05:C0:BD:DF:08:C6, valid until 2035.
ISRG_ROOT_X1 = """
-----BEGIN CERTIFICATE-----
MIIFazCCA1OgAwIBAgIRAIIQz7DSQONZRGPgu2OCiwAwDQYJKoZIhvcNAQELBQAw
TzELMAkGA1UEBhMCVVMxKTAnBgNVBAoTIEludGVybmV0IFNlY3VyaXR5IFJlc2Vh
cmNoIEdyb3VwMRUwEwYDVQQDEwxJU1JHIFJvb3QgWDEwHhcNMTUwNjA0MTEwNDM4
WhcNMzUwNjA0MTEwNDM4WjBPMQswCQYDVQQGEwJVUzEpMCcGA1UEChMgSW50ZXJu
ZXQgU2VjdXJpdHkgUmVzZWFyY2ggR3JvdXAxFTATBgNVBAMTDElTUkcgUm9vdCBY
MTCCAiIwDQYJKoZIhvcNAQEBBQADggIPADCCAgoCggIBAK3oJHP0FDfzm54rVygc
h77ct984kIxuPOZXoHj3dcKi/vVqbvYATyjb3miGbESTtrFj/RQSa78f0uoxmyF+
0TM8ukj13Xnfs7j/EvEhmkvBioZxaUpmZmyPfjxwv60pIgbz5MDmgK7iS4+3mX6U
A5/TR5d8mUgjU+g4rk8Kb4Mu0UlXjIB0ttov0DiNewNwIRt18jA8+o+u3dpjq+sW
T8KOEUt+zwvo/7V3LvSye0rgTBIlDHCNAymg4VMk7BPZ7hm/ELNKjD+Jo2FR3qyH
B5T0Y3HsLuJvW5iB4YlcNHlsdu87kGJ55tukmi8mxdAQ4Q7e2RCOFvu396j3x+UC
B5iPNgiV5+I3lg02dZ77DnKxHZu8A/lJBdiB3QW0KtZB6awBdpUKD9jf1b0SHzUv
KBds0pjBqAlkd25HN7rOrFleaJ1/ctaJxQZBKT5ZPt0m9STJEadao0xAH0ahmbWn
OlFuhjuefXKnEgV4We0+UXgVCwOPjdAvBbI+e0ocS3MFEvzG6uBQE3xDk3SzynTn
jh8BCNAw1FtxNrQHusEwMFxIt4I7mKZ9YIqioymCzLq9gwQbooMDQaHWBfEbwrbw
qHyGO0aoSCqI3Haadr8faqU9GY/rOPNk3sgrDQoo//fb4hVC1CLQJ13hef4Y53CI
rU7m2Ys6xt0nUW7/vGT1M0NPAgMBAAGjQjBAMA4GA1UdDwEB/wQEAwIBBjAPBgNV
HRMBAf8EBTADAQH/MB0GA1UdDgQWBBR5tFnme7bl5AFzgAiIyBpY9umbbjANBgkq
hkiG9w0BAQsFAAOCAgEAVR9YqbyyqFDQDLHYGmkgJykIrGF1XIpu+ILlaS/V9lZL
ubhzEFnTIZd+50xx+7LSYK05qAvqFyFWhfFQDlnrzuBZ6brJFe+GnY+EgPbk6ZGQ
3BebYhtF8GaV0nxvwuo77x/Py9auJ/GpsMiu/X1+mvoiBOv/2X/qkSsisRcOj/KK
NFtY2PwByVS5uCbMiogziUwthDyC3+6WVwW6LLv3xLfHTjuCvjHIInNzktHCgKQ5
ORAzI4JMPJ+GslWYHb4phowim57iaztXOoJwTdwJx4nLCgdNbOhdjsnvzqvHu7Ur
TkXWStAmzOVyyghqpZXjFaH3pO3JLF+l+/+sKAIuvtd7u+Nxe5AW0wdeRlN8NwdC
jNPElpzVmbUq4JUagEiuTDkHzsxHpFKVK7q4+63SM1N95R1NbdWhscdCb+ZAJzVc
oyi3B43njTOQ5yOf+1CceWxG1bQVs5ZufpsMljq4Ui0/1lvh+wjChP4kqKOJ2qxq
4RgqsahDYVvTH9w7jXbyLeiNdd8XM2w9U/t7y0Ff/9yi0GE44Za4rF2LN9d11TPA
mRGunUHBcnWEvgJBQl9nJEiU0Zsnvgc/ubhPgXRR4Xq37Z0j4r7g1SgEEzwxA57d
emyPxgcYxn/eR44/KJ4EBs+lVDR3veyJm+kXQ99b21/+jh5Xos1AnX5iItreGCc=
-----END CERTIFICATE-----
"""


def tls_context():
    """Azure Linux's base image trusts only Microsoft's and DigiCert's root
    certificates, so it cannot check Open-Meteo's certificate (Let's Encrypt).
    Trust ISRG Root X1 always, and also the public roots that ship in the same
    image with pip (certifi: Mozilla's list), read from the file itself."""
    context = ssl.create_default_context()
    context.load_verify_locations(cadata=ISRG_ROOT_X1)
    for package, parts in (("certifi", ("cacert.pem",)), ("pip", ("_vendor", "certifi", "cacert.pem"))):
        try:
            spec = importlib.util.find_spec(package)
        except (ImportError, ValueError):
            spec = None
        for folder in (spec.submodule_search_locations or []) if spec else []:
            path = os.path.join(folder, *parts)
            if os.path.isfile(path):
                try:
                    context.load_verify_locations(cafile=path)
                except (OSError, ssl.SSLError) as error:
                    print(f"Could not read the root certificates in {path}: {error}", flush=True)
                    continue
                print(f"Trusting ISRG Root X1 and the public root certificates in {path}", flush=True)
                return context
    print("Trusting ISRG Root X1 and this image's own root certificates", flush=True)
    return context


TLS = tls_context()


def fetch(url):
    request = urllib.request.Request(url, headers={"User-Agent": "me7-lab-weather-mcp"})
    with urllib.request.urlopen(request, timeout=10, context=TLS) as response:
        return json.load(response)


def names(city):
    """Open-Meteo's search takes a place name alone, and finds nothing for
    "Seoul, South Korea" or "Seoul Korea": also try the name before a comma,
    then without its last word or two (a country or state)."""
    first = city.split(",")[0].strip()
    words = first.split()
    tries = [city.strip(), first] + [" ".join(words[:n]) for n in range(len(words) - 1, max(len(words) - 3, 0), -1)]
    return list(dict.fromkeys(t for t in tries if t))


def weather(city):
    place = None
    for name in names(city):
        found = fetch("https://geocoding-api.open-meteo.com/v1/search?" + urllib.parse.urlencode({"name": name, "count": 1}))
        places = found.get("results") or []
        if places:
            place = places[0]
            break
    if place is None:
        return None, f"No place named {city} was found."
    now = fetch("https://api.open-meteo.com/v1/forecast?" + urllib.parse.urlencode({
        "latitude": place["latitude"], "longitude": place["longitude"],
        "current": "temperature_2m,relative_humidity_2m,wind_speed_10m,weather_code", "timezone": "auto",
    }))["current"]
    data = {
        "place": ", ".join(dict.fromkeys(p for p in (place.get("name"), place.get("admin1"), place.get("country")) if p)),
        "time": now.get("time"),
        "temperatureC": now.get("temperature_2m"),
        "humidityPercent": now.get("relative_humidity_2m"),
        "windKmh": now.get("wind_speed_10m"),
        "conditions": CODES.get(now.get("weather_code"), "unknown"),
        "source": "Weather data by Open-Meteo.com (CC BY 4.0)",
    }
    text = (f"{data['place']} at {data['time']} local time: {data['conditions']}, {data['temperatureC']} °C, "
            f"humidity {data['humidityPercent']}%, wind {data['windKmh']} km/h. {data['source']}.")
    return data, text


def handle(message):
    """The reply to one JSON-RPC message, or None for a notification. Never raises."""
    try:
        return answer(message)
    except Exception as error:  # a bug here must still answer, not drop the connection
        if message.get("id") is None:
            return None
        return {"jsonrpc": "2.0", "id": message.get("id"), "error": {"code": -32603, "message": f"Internal error: {error}"}}


def answer(message):
    method, ident, params = message.get("method"), message.get("id"), message.get("params") or {}
    if ident is None:
        return None
    if not isinstance(params, dict):
        return {"jsonrpc": "2.0", "id": ident, "error": {"code": -32602, "message": "params must be an object"}}
    if method == "initialize":
        asked = params.get("protocolVersion")
        result = {
            "protocolVersion": asked if asked in PROTOCOLS else PROTOCOLS[0],
            "capabilities": {"tools": {"listChanged": False}},
            "serverInfo": {
                "name": "me7lab-weather",
                "title": "ME7 Lab weather",
                "version": "1.0.0",
                "icons": [ICON],
                "websiteUrl": "https://github.com/patrick-shim/ME7-LAB-HYDRATOR",
            },
        }
    elif method == "ping":
        result = {}
    elif method == "tools/list":
        result = {"tools": [TOOL]}
    elif method == "tools/call":
        if params.get("name") != TOOL["name"]:
            return {"jsonrpc": "2.0", "id": ident, "error": {"code": -32602, "message": "Unknown tool"}}
        arguments = params.get("arguments") or {}
        if not isinstance(arguments, dict):
            return {"jsonrpc": "2.0", "id": ident, "error": {"code": -32602, "message": "arguments must be an object"}}
        city = str(arguments.get("city") or "").strip()
        if not city:
            result = {"content": [{"type": "text", "text": "Give a city name."}], "isError": True}
        else:
            try:
                data, text = weather(city)
                result = {"content": [{"type": "text", "text": text}], "isError": data is None}
                if data is not None:
                    result["structuredContent"] = data
            except Exception as error:  # a network or Open-Meteo failure is the tool's answer, not a crash
                print(f"Open-Meteo could not be reached: {error}", flush=True)
                result = {"content": [{"type": "text", "text": f"Open-Meteo could not be reached: {error}"}], "isError": True}
    else:
        return {"jsonrpc": "2.0", "id": ident, "error": {"code": -32601, "message": f"Method not found: {method}"}}
    return {"jsonrpc": "2.0", "id": ident, "result": result}


class Handler(BaseHTTPRequestHandler):
    def reply(self, status, body=None):
        data = b"" if body is None else json.dumps(body).encode()
        self.send_response(status)
        if body is not None:
            self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    def body(self):
        """The request body, sent with Content-Length or in chunks; at most LIMIT bytes."""
        if "chunked" in self.headers.get("Transfer-Encoding", "").lower():
            data = b""
            while True:
                size = int(self.rfile.readline().split(b";")[0].strip() or b"0", 16)
                if size == 0:
                    while self.rfile.readline() not in (b"\r\n", b"\n", b""):
                        pass  # trailers
                    return data
                if len(data) + size > LIMIT:
                    raise ValueError("request too large")
                data += self.rfile.read(size)
                self.rfile.readline()  # the line end after each chunk
        length = int(self.headers.get("Content-Length") or 0)
        if length > LIMIT:
            raise ValueError("request too large")
        return self.rfile.read(length)

    def do_GET(self):
        if self.path == "/healthz":
            return self.reply(200, {"status": "ok"})
        # No server-sent event stream: replies come with each POST.
        self.send_response(405)
        self.send_header("Allow", "POST")
        self.send_header("Content-Length", "0")
        self.end_headers()

    def do_DELETE(self):
        self.reply(405)

    def do_POST(self):
        if urllib.parse.urlsplit(self.path).path.rstrip("/") != "/mcp":
            return self.reply(404, {"error": "Not found"})
        if not KEY or not hmac.compare_digest(self.headers.get("x-me7lab-key", ""), KEY):
            return self.reply(401, {"error": "Unauthorized"})
        try:
            message = json.loads(self.body() or b"null")
        except (ValueError, json.JSONDecodeError):
            return self.reply(400, {"jsonrpc": "2.0", "id": None, "error": {"code": -32700, "message": "Parse error"}})
        if isinstance(message, list):
            replies = [r for r in (handle(m) for m in message if isinstance(m, dict)) if r is not None]
            return self.reply(200, replies) if replies else self.reply(202)
        if not isinstance(message, dict):
            return self.reply(400, {"jsonrpc": "2.0", "id": None, "error": {"code": -32600, "message": "Invalid request"}})
        answer = handle(message)
        return self.reply(202) if answer is None else self.reply(200, answer)

    def log_message(self, fmt, *args):
        print("%s %s" % (self.address_string(), fmt % args), flush=True)


if __name__ == "__main__":
    ThreadingHTTPServer(("0.0.0.0", int(os.environ.get("PORT", "8080"))), Handler).serve_forever()
