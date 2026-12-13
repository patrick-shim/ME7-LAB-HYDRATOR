# The lab's weather MCP server. The app runs this file in an Azure Container
# App (image mcr.microsoft.com/azurelinux/base/python, standard library only)
# as `python3 -c <this file>`. It speaks MCP over streamable HTTP at /mcp with
# plain JSON replies, and has one tool, get_current_weather, which reads
# Open-Meteo (no API key; weather data by Open-Meteo.com, CC BY 4.0).
# Only the lab's Azure AI Gateway calls it: every request must carry the
# header x-e7lab-key with the key the app gave both of them.
import hmac
import json
import os
import urllib.parse
import urllib.request
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

KEY = os.environ.get("MCP_KEY", "")
PROTOCOLS = ("2025-06-18", "2025-03-26", "2024-11-05")
LIMIT = 1_000_000  # bytes in one request
TOOL = {
    "name": "get_current_weather",
    "title": "Current weather",
    "description": "Current temperature, humidity, wind and conditions for a city, from Open-Meteo.",
    "inputSchema": {
        "type": "object",
        "properties": {"city": {"type": "string", "description": "City name, for example Seoul or Seattle"}},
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


def fetch(url):
    request = urllib.request.Request(url, headers={"User-Agent": "e7-lab-weather-mcp"})
    with urllib.request.urlopen(request, timeout=10) as response:
        return json.load(response)


def weather(city):
    found = fetch("https://geocoding-api.open-meteo.com/v1/search?" + urllib.parse.urlencode({"name": city, "count": 1}))
    places = found.get("results") or []
    if not places:
        return None, f"No place named {city} was found."
    place = places[0]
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
            "serverInfo": {"name": "e7lab-weather", "version": "1.0.0"},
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
        if not KEY or not hmac.compare_digest(self.headers.get("x-e7lab-key", ""), KEY):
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
