"""RTT helper for LiveCaptions Translator.

1. Local proxy on 127.0.0.1 that LiveCaptions Translator uses as its "OpenAI"
   endpoint. The real key stays in the OPENAI_API_KEY user environment
   variable; the translator only knows a local token from config.json.
2. Small always-on-top window that suggests replies (English + Korean) from
   the most recent captions. Trigger: the button or the global hotkey.

Standard library only. Run with pythonw to avoid a console window.
"""
import collections
import ctypes
import http.client
import json
import os
import queue
import re
import sqlite3
import subprocess
import sys
import threading
import time
import tkinter as tk
from ctypes import wintypes
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from tkinter import messagebox

HERE = Path(__file__).resolve().parent
OPENAI_HOST = "api.openai.com"
OPENAI_PATH = "/v1/chat/completions"
MARK = "\U0001F524"  # the translator wraps the sentence in this emoji

DEFAULTS = {
    "port": 8765,
    "proxy_token": "",
    "translate_model": "gpt-5.4-mini",
    "translate_extra": {"reasoning_effort": "none"},
    "reply_model": "gpt-5.4-mini",
    "reply_extra": {"reasoning_effort": "none"},
    "translator_exe": r"C:\Users\user\AppData\Local\Programs\LiveCaptionsTranslator\LiveCaptionsTranslator.exe",
    "start_translator": True,
    "context_seconds": 180,
    "context_lines": 14,
    "hotkey": "ctrl+alt+r",
    # Minimize the translator window once when RTT starts (it keeps translating).
    "minimize_translator": True,
    "translator_title": "LiveCaptions Translator",
    # Extra environment for the translator process (.NET GC settings, less memory).
    "translator_env": {"DOTNET_gcConcurrent": "0", "DOTNET_GCgen0MaxBudget": "0x600000", "DOTNET_GCConserveMemory": "9"},
    # USD per 1M tokens, keyed by the model names used above.
    "prices": {"gpt-5.4-mini": {"input": 0.75, "cached_input": 0.075, "output": 4.5}},
}
USAGE_FILE = HERE / "usage.json"  # cost per day, kept across restarts

REPLY_SYSTEM = (
    "You help a Korean speaker join a casual English voice chat on Discord "
    "(streamers and friends talking). You receive the most recent transcript "
    "lines, oldest first. They come from live speech-to-text, so lines may be "
    "cut off, overlap each other or contain recognition errors.\n"
    "Find the LAST SENTENCE that was said: the final complete thought in the "
    "transcript. If the final line is only a short cut-off fragment, use the "
    "last complete sentence instead, merged with the fragment when the "
    "fragment continues it. Write replies to that sentence only. Use earlier "
    "lines only to understand what it means. Do not reply to older topics.\n"
    "Output exactly these 8 lines and nothing else, following this template:\n"
    "▶ <the last sentence in English, lightly cleaned up>\n"
    "<its Korean translation in casual 반말>\n"
    "<reply 1: a natural, casual English sentence I could say right now>\n"
    "<Korean translation of reply 1 in casual 반말>\n"
    "<reply 2 in English>\n"
    "<Korean translation of reply 2>\n"
    "<reply 3 in English>\n"
    "<Korean translation of reply 3>\n"
    "Always give 3 different replies. Never write labels such as 'Line 1:' or "
    "'Reply 1:', numbering, headings or intro text. Never invent facts that are not in "
    "the transcript. If nothing intelligible was said, say so in one Korean "
    "line instead."
)


def load_config():
    cfg = dict(DEFAULTS)
    path = HERE / "config.json"
    if path.exists():
        cfg.update(json.loads(path.read_text(encoding="utf-8")))
    return cfg


def load_key():
    key = os.environ.get("OPENAI_API_KEY")
    if key:
        return key
    import winreg
    try:
        with winreg.OpenKey(winreg.HKEY_CURRENT_USER, "Environment") as h:
            return winreg.QueryValueEx(h, "OPENAI_API_KEY")[0]
    except OSError:
        return ""


CFG = load_config()
KEY = load_key()


def cost_of(model, usage):
    """USD for one response, or None when the model has no configured price."""
    price = CFG["prices"].get(model)
    if not price:
        return None
    total_in = usage.get("prompt_tokens", 0)
    cached = (usage.get("prompt_tokens_details") or {}).get("cached_tokens", 0)
    out = usage.get("completion_tokens", 0)
    return (
        (total_in - cached) * price["input"]
        + cached * price.get("cached_input", price["input"])
        + out * price["output"]
    ) / 1e6


def load_usage():
    try:
        data = json.loads(USAGE_FILE.read_text(encoding="utf-8"))
        return data if isinstance(data, dict) else {}
    except (OSError, ValueError):
        return {}


class State:
    def __init__(self):
        self.lock = threading.Lock()
        self.calls = 0
        self.errors = 0
        self.tokens_in = 0
        self.tokens_out = 0
        self.last_error = ""
        self.latest_text = ""
        self.latest_at = 0.0
        self.last_reply = ""
        self.reply_busy = False
        self.log_entries = 0
        self.log_tail = ""
        self.started = time.time()
        self.cost = 0.0
        self.day = time.strftime("%Y-%m-%d")
        self.today_cost = float(load_usage().get(self.day, 0.0))
        self.recent = collections.deque()  # (time, cost) of the last 5 minutes
        self.unpriced = False
        self.dirty = False

    def record(self, model, usage):
        cost = cost_of(model, usage)
        with self.lock:
            self.tokens_in += usage.get("prompt_tokens", 0)
            self.tokens_out += usage.get("completion_tokens", 0)
            if cost is None:
                self.unpriced = True
                return
            day = time.strftime("%Y-%m-%d")
            if day != self.day:
                self.day, self.today_cost = day, 0.0
            self.cost += cost
            self.today_cost += cost
            self.recent.append((time.time(), cost))
            self.dirty = True

    def hourly_rate(self):
        """USD per hour, extrapolated from the last 5 minutes."""
        now = time.time()
        with self.lock:
            while self.recent and now - self.recent[0][0] > 300:
                self.recent.popleft()
            window = min(300.0, max(30.0, now - self.started))
            return sum(c for _, c in self.recent) / window * 3600

    def save(self):
        with self.lock:
            if not self.dirty:
                return
            day, value, self.dirty = self.day, round(self.today_cost, 6), False
        data = load_usage()
        data[day] = value
        try:
            USAGE_FILE.write_text(json.dumps(data, indent=2, sort_keys=True), encoding="utf-8")
        except OSError:
            pass

    def snapshot(self):
        with self.lock:
            return {
                "calls": self.calls, "errors": self.errors,
                "tokens_in": self.tokens_in, "tokens_out": self.tokens_out,
                "last_error": self.last_error, "latest_text": self.latest_text,
                "last_reply": self.last_reply, "reply_busy": self.reply_busy,
                "log_entries": self.log_entries, "log_tail": self.log_tail,
                "cost": round(self.cost, 6), "today_cost": round(self.today_cost, 6),
                "unpriced": self.unpriced,
            }


STATE = State()
UI = queue.Queue()
_local = threading.local()


def auth_headers():
    return {"Content-Type": "application/json", "Authorization": "Bearer " + KEY}


def openai_post(body):
    """POST on a per-thread keep-alive connection. Returns (status, bytes)."""
    data = json.dumps(body).encode("utf-8")
    for attempt in (0, 1):
        conn = getattr(_local, "conn", None)
        if conn is None:
            conn = http.client.HTTPSConnection(OPENAI_HOST, timeout=20)
            _local.conn = conn
        try:
            conn.request("POST", OPENAI_PATH, data, auth_headers())
            resp = conn.getresponse()
            return resp.status, resp.read()
        except (http.client.HTTPException, OSError):
            conn.close()
            _local.conn = None
            if attempt:
                raise


class Proxy(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, *args):
        pass

    def _send(self, status, payload):
        data = payload if isinstance(payload, bytes) else json.dumps(payload, ensure_ascii=False).encode("utf-8")
        self.send_response(status)
        self.send_header("Content-Type", "application/json; charset=utf-8")
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    def _authorized(self):
        return self.headers.get("Authorization", "") == "Bearer " + CFG["proxy_token"]

    def do_GET(self):
        if not self._authorized():
            return self._send(401, {"error": {"message": "bad local token"}})
        if self.path == "/status":
            return self._send(200, STATE.snapshot())
        return self._send(404, {"error": {"message": "not found"}})

    def do_POST(self):
        length = int(self.headers.get("Content-Length") or 0)
        raw = self.rfile.read(length)
        if not self._authorized():
            return self._send(401, {"error": {"message": "bad local token"}})
        if self.path == "/suggest":
            UI.put(("trigger",))
            return self._send(200, {"ok": True})
        if not self.path.endswith("/chat/completions"):
            return self._send(404, {"error": {"message": "not found"}})
        try:
            messages = json.loads(raw)["messages"]
        except (ValueError, KeyError, TypeError):
            return self._send(400, {"error": {"message": "invalid request"}})
        last_user = next((m.get("content", "") for m in reversed(messages) if m.get("role") == "user"), "")
        text = last_user.replace(MARK, "").strip()
        with STATE.lock:
            STATE.latest_text, STATE.latest_at = text, time.time()
        # Rebuild the request so only fields OpenAI accepts are sent.
        body = {"model": CFG["translate_model"], "messages": messages, **CFG["translate_extra"]}
        try:
            status, data = openai_post(body)
        except Exception as exc:  # network failure
            with STATE.lock:
                STATE.errors += 1
                STATE.last_error = repr(exc)[:200]
            return self._send(502, {"error": {"message": "upstream failed: " + repr(exc)[:200]}})
        usage = None
        if status == 200:
            try:
                usage = json.loads(data).get("usage")
            except ValueError:
                pass
        with STATE.lock:
            STATE.calls += 1
            if status != 200:
                STATE.errors += 1
                STATE.last_error = f"{status} {data[:200].decode('utf-8', 'replace')}"
        if usage:
            STATE.record(CFG["translate_model"], usage)
        self._send(status, data)


class Server(ThreadingHTTPServer):
    allow_reuse_address = False
    daemon_threads = True


def recent_lines():
    """Recent English source sentences, oldest first."""
    db = Path(CFG["translator_exe"]).parent / "translation_history.db"
    rows = []
    if db.exists():
        try:
            con = sqlite3.connect(f"file:{db.as_posix()}?mode=ro", uri=True, timeout=1)
            try:
                rows = con.execute(
                    "select Timestamp, SourceText from TranslationHistory order by Id desc limit ?",
                    (int(CFG["context_lines"]),),
                ).fetchall()
            finally:
                con.close()
        except sqlite3.Error:
            rows = []
    now = time.time()

    def age(ts):
        try:
            return now - float(ts)
        except (TypeError, ValueError):
            return 0.0

    fresh = [r for r in rows if age(r[0]) <= CFG["context_seconds"]] or rows[:6]
    lines = []
    for _, text in reversed(fresh):
        text = (text or "").strip()
        if not text:
            continue
        if lines and (text in lines[-1] or lines[-1] in text):
            lines[-1] = max(lines[-1], text, key=len)
        else:
            lines.append(text)
    with STATE.lock:
        latest, latest_at = STATE.latest_text, STATE.latest_at
    if latest and now - latest_at < 20 and not any(latest in l or l in latest for l in lines[-2:]):
        lines.append(latest)
    return lines


def generate_reply():
    with STATE.lock:
        if STATE.reply_busy:
            return
        STATE.reply_busy = True
    try:
        lines = recent_lines()
        if not lines:
            UI.put(("set", "최근 자막이 없습니다. LiveCaptions Translator가 켜져 있는지 확인하세요."))
            return
        UI.put(("set", "생성 중…"))
        user = "Transcript (oldest first):\n" + "\n".join("- " + l for l in lines[-8:])
        body = {
            "model": CFG["reply_model"],
            "messages": [
                {"role": "system", "content": REPLY_SYSTEM},
                {"role": "user", "content": user},
            ],
            "stream": True,
            "stream_options": {"include_usage": True},
            **CFG["reply_extra"],
        }
        conn = http.client.HTTPSConnection(OPENAI_HOST, timeout=30)
        try:
            conn.request("POST", OPENAI_PATH, json.dumps(body).encode("utf-8"), auth_headers())
            resp = conn.getresponse()
            if resp.status != 200:
                detail = resp.read()[:300].decode("utf-8", "replace")
                UI.put(("set", f"오류 {resp.status}: {detail}"))
                return
            text = ""
            for raw in resp:
                line = raw.decode("utf-8", "replace").strip()
                if not line.startswith("data: "):
                    continue
                payload = line[6:]
                if payload == "[DONE]":
                    break
                try:
                    chunk = json.loads(payload)
                except ValueError:
                    continue
                if chunk.get("usage"):
                    STATE.record(CFG["reply_model"], chunk["usage"])
                choices = chunk.get("choices") or []
                delta = choices[0].get("delta", {}).get("content") if choices else None
                if delta:
                    text += delta
                    UI.put(("set", text))
            with STATE.lock:
                STATE.last_reply = text
        finally:
            conn.close()
    except Exception as exc:
        UI.put(("set", "오류: " + repr(exc)[:300]))
    finally:
        with STATE.lock:
            STATE.reply_busy = False


MODS = {"alt": 0x0001, "ctrl": 0x0002, "shift": 0x0004, "win": 0x0008}


def hotkey_loop():
    parts = [p.strip().lower() for p in CFG["hotkey"].split("+") if p.strip()]
    mods, vk = 0, 0
    for p in parts:
        if p in MODS:
            mods |= MODS[p]
        elif len(p) == 1:
            vk = ord(p.upper())
        elif p.startswith("f") and p[1:].isdigit():
            vk = 0x70 + int(p[1:]) - 1
    user32 = ctypes.windll.user32
    if not vk or not user32.RegisterHotKey(None, 1, mods | 0x4000, vk):
        UI.put(("hotkey_failed",))
        return
    msg = wintypes.MSG()
    while user32.GetMessageW(ctypes.byref(msg), None, 0, 0) > 0:
        if msg.message == 0x0312:  # WM_HOTKEY
            UI.put(("trigger",))


def minimize_translator(wait=40.0, settle=6.0):
    """Minimize the translator window once at startup; later restores are left alone."""
    user32 = ctypes.WinDLL("user32")
    user32.FindWindowW.restype = wintypes.HWND
    user32.FindWindowW.argtypes = [wintypes.LPCWSTR, wintypes.LPCWSTR]
    for fn in (user32.IsWindowVisible, user32.IsIconic):
        fn.argtypes = [wintypes.HWND]
    user32.ShowWindow.argtypes = [wintypes.HWND, ctypes.c_int]
    deadline = time.time() + wait
    done_at = None
    while time.time() < deadline:
        hwnd = user32.FindWindowW(None, CFG["translator_title"])
        if hwnd and user32.IsWindowVisible(hwnd) and not user32.IsIconic(hwnd):
            user32.ShowWindow(hwnd, 7)  # SW_SHOWMINNOACTIVE: no focus change
            done_at = done_at or time.time()
        if done_at and time.time() - done_at > settle:
            return
        time.sleep(0.5)


def translator_running():
    try:
        out = subprocess.run(
            ["tasklist", "/FI", "IMAGENAME eq LiveCaptionsTranslator.exe", "/NH", "/FO", "CSV"],
            capture_output=True, text=True, creationflags=0x08000000, timeout=10,
        ).stdout
        return "LiveCaptionsTranslator" in out  # table output truncates long names
    except Exception:
        return True  # unknown: do not start a second copy


LABEL = re.compile(r"^(?:line|reply|option)\s*\d+\s*[:.)-]\s*", re.I)


def has_hangul(s):
    return any("\uac00" <= ch <= "\ud7a3" for ch in s)


def history_rows(after_id, limit):
    """Rows of the translator's history newer than after_id, oldest first."""
    db = Path(CFG["translator_exe"]).parent / "translation_history.db"
    if not db.exists():
        return []
    try:
        con = sqlite3.connect(f"file:{db.as_posix()}?mode=ro", uri=True, timeout=0.2)
        try:
            rows = con.execute(
                "select Id, Timestamp, SourceText, TranslatedText from TranslationHistory "
                "where Id > ? order by Id desc limit ?", (after_id, limit),
            ).fetchall()
        finally:
            con.close()
    except sqlite3.Error:
        return []
    return rows[::-1]


class App:
    BG, FG = "#1e1f22", "#e8e8e8"
    LOG_START_ROWS = 300
    LOG_MAX_LINES = 6000

    def __init__(self, root):
        self.root = root
        self.hotkey_ok = True
        self.log_last_id = 0
        self.log_last_src = ""
        root.title("RTT 답변 추천")
        root.geometry("520x620+60+60")
        root.configure(bg=self.BG)
        root.attributes("-topmost", True)
        panes = tk.PanedWindow(root, orient="vertical", bg="#2b2d31", sashwidth=5, bd=0)
        panes.pack(fill="both", expand=True)

        # Upper pane: scrollable caption history.
        log_frame = tk.Frame(panes, bg=self.BG)
        scroll = tk.Scrollbar(log_frame)
        scroll.pack(side="right", fill="y")
        self.log = tk.Text(
            log_frame, wrap="word", font=("Malgun Gothic", 10), bg=self.BG, fg=self.FG,
            relief="flat", padx=10, pady=6, state="disabled", yscrollcommand=scroll.set,
        )
        self.log.pack(side="left", fill="both", expand=True)
        scroll.configure(command=self.log.yview)
        self.log.tag_configure("time", foreground="#6c7079", font=("Malgun Gothic", 8))
        self.log.tag_configure("src", foreground="#c9ccd1")
        self.log.tag_configure("dst", foreground="#a5d8ff", spacing3=6)
        self.log.mark_set("last", "end-1c")
        self.log.mark_gravity("last", "left")
        panes.add(log_frame, minsize=80, stretch="always")

        # Lower pane: reply suggestions.
        reply_frame = tk.Frame(panes, bg=self.BG)
        top = tk.Frame(reply_frame, bg=self.BG)
        top.pack(fill="x", padx=8, pady=(8, 4))
        self.button = tk.Button(
            top, text=f"답변 추천  ({CFG['hotkey'].title()})", command=self.trigger,
            font=("Malgun Gothic", 10, "bold"), bg="#3b5bdb", fg="white",
            activebackground="#4c6ef5", activeforeground="white", relief="flat", padx=10, pady=4,
        )
        self.button.pack(side="left")
        info = tk.Frame(top, bg=self.BG)
        info.pack(side="right", fill="x", expand=True)
        self.money = tk.Label(info, text="", font=("Malgun Gothic", 10, "bold"), bg=self.BG, fg="#69db7c", anchor="e")
        self.money.pack(fill="x")
        self.status = tk.Label(info, text="", font=("Malgun Gothic", 8), bg=self.BG, fg="#8b8f97", anchor="e")
        self.status.pack(fill="x")
        self.text = tk.Text(
            reply_frame, wrap="word", font=("Malgun Gothic", 11), bg=self.BG, fg=self.FG,
            relief="flat", padx=10, pady=6, spacing1=2, spacing3=2, state="disabled", height=11,
        )
        self.text.pack(fill="both", expand=True, padx=4, pady=(0, 6))
        self.text.tag_configure("sum", foreground="#ffd43b")
        self.text.tag_configure("en", foreground="#ffffff", font=("Malgun Gothic", 11, "bold"))
        self.text.tag_configure("ko", foreground="#a5d8ff")
        panes.add(reply_frame, minsize=150, stretch="never")

        self.render("버튼이나 단축키를 누르면 마지막 문장에 대한 답변을 추천합니다.")
        self.poll_log(first=True)
        root.after(100, self.pump)
        root.after(1000, self.tick)

    def trigger(self):
        threading.Thread(target=generate_reply, daemon=True).start()

    def render(self, content):
        self.text.configure(state="normal")
        self.text.delete("1.0", "end")
        # Layout is fixed here, so stray blank lines from the model do not matter.
        lines = [LABEL.sub("", l.strip()) for l in content.split("\n") if l.strip()]
        for i, line in enumerate(lines):
            tag = "sum" if i == 0 else ("ko" if has_hangul(line) else "en")
            if tag == "en":
                self.text.insert("end", "\n")
            self.text.insert("end", line + "\n", tag)
        self.text.configure(state="disabled")

    def poll_log(self, first=False):
        rows = history_rows(self.log_last_id, self.LOG_START_ROWS if first else 50)
        if rows:
            at_bottom = first or self.log.yview()[1] >= 0.999
            self.log.configure(state="normal")
            for row_id, ts, src, dst in rows:
                self.log_last_id = max(self.log_last_id, row_id)
                src, dst = (src or "").strip(), (dst or "").strip()
                if not src:
                    continue
                prev = self.log_last_src
                stem = prev.rstrip(" .?!,")  # captions end a cut-off line with a period
                if prev and src.rstrip(" .?!,") in prev:
                    continue  # a shorter repeat of the line already shown
                if stem and (src.startswith(stem) or (len(stem) > 25 and src.startswith(stem[:25]))):
                    self.log.delete("last", "end-1c")  # the same sentence, grown longer
                else:
                    self.log.mark_set("last", "end-1c")
                try:
                    stamp = time.strftime("%H:%M:%S", time.localtime(float(ts)))
                except (TypeError, ValueError):
                    stamp = ""
                self.log.insert("end", stamp + "\n", "time")
                self.log.insert("end", src + "\n", "src")
                self.log.insert("end", dst + "\n", "dst")
                self.log_last_src = src
            if int(self.log.index("end-1c").split(".")[0]) > self.LOG_MAX_LINES:
                self.log.delete("1.0", f"{self.LOG_MAX_LINES // 3}.0")
            self.log.configure(state="disabled")
            if at_bottom:
                self.log.see("end")
            with STATE.lock:
                STATE.log_entries = self.log.get("1.0", "end-1c").count("\n") // 3
                STATE.log_tail = self.log.get("end-7l", "end-1c")
        self.root.after(1000, self.poll_log)

    def pump(self):
        latest = None
        try:
            while True:
                item = UI.get_nowait()
                if item[0] == "trigger":
                    self.trigger()
                elif item[0] == "set":
                    latest = item[1]
                elif item[0] == "hotkey_failed":
                    self.hotkey_ok = False
        except queue.Empty:
            pass
        if latest is not None:
            self.render(latest)
        self.root.after(100, self.pump)

    def tick(self):
        s = STATE.snapshot()
        money = f"세션 ${s['cost']:.3f} · 오늘 ${s['today_cost']:.3f} · 시간당 ~${STATE.hourly_rate():.2f}"
        if s["unpriced"]:
            money += " · 단가 없는 모델 제외"
        parts = [f"번역 {s['calls']}회", f"토큰 {s['tokens_in']:,}/{s['tokens_out']:,}"]
        if s["errors"]:
            parts.append(f"오류 {s['errors']}")
        if not self.hotkey_ok:
            parts.append("단축키 등록 실패")
        self.money.configure(text=money)
        self.status.configure(text=" · ".join(parts))
        self.ticks = getattr(self, "ticks", 0) + 1
        if self.ticks % 15 == 0:
            STATE.save()
        self.root.after(1000, self.tick)


def main():
    root = tk.Tk()
    if not KEY:
        root.withdraw()
        messagebox.showerror("RTT", "OPENAI_API_KEY 사용자 환경변수가 없습니다.")
        return 1
    if not CFG["proxy_token"]:
        root.withdraw()
        messagebox.showerror("RTT", "config.json에 proxy_token이 없습니다.")
        return 1
    try:
        server = Server(("127.0.0.1", int(CFG["port"])), Proxy)
    except OSError:
        root.withdraw()
        messagebox.showerror("RTT", f"포트 {CFG['port']}를 열 수 없습니다. 이미 실행 중일 수 있습니다.")
        return 1
    threading.Thread(target=server.serve_forever, daemon=True).start()
    threading.Thread(target=hotkey_loop, daemon=True).start()
    exe = Path(CFG["translator_exe"])
    if CFG["start_translator"] and exe.exists() and not translator_running():
        env = dict(os.environ, **{k: str(v) for k, v in CFG["translator_env"].items()})
        subprocess.Popen([str(exe)], cwd=str(exe.parent), env=env)
    if CFG["minimize_translator"]:
        threading.Thread(target=minimize_translator, daemon=True).start()
    App(root)
    root.mainloop()
    STATE.save()
    server.shutdown()
    return 0


if __name__ == "__main__":
    sys.exit(main())
