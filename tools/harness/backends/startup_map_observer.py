"""Observe the first mapped large window on a private Weston before client startup returns."""
from __future__ import annotations

import ctypes as c
import ctypes.util
import selectors
import socket
import threading
import time
from pathlib import Path


def painted_promptly(frame: dict) -> bool:
    """Allow scheduling noise, but not seconds of a mapped blank surface."""
    elapsed = frame.get("first_painted_seconds")
    return type(elapsed) in (int, float) and 0 <= elapsed <= 2.0


class _Attributes(c.Structure):
    _fields_ = [(name, kind) for name, kind in (
        ("x", c.c_int), ("y", c.c_int), ("width", c.c_int), ("height", c.c_int),
        ("border_width", c.c_int), ("depth", c.c_int), ("visual", c.c_void_p),
        ("root", c.c_ulong), ("class_", c.c_int), ("bit_gravity", c.c_int),
        ("win_gravity", c.c_int), ("backing_store", c.c_int),
        ("backing_planes", c.c_ulong), ("backing_pixel", c.c_ulong),
        ("save_under", c.c_int), ("colormap", c.c_ulong), ("map_installed", c.c_int),
        ("map_state", c.c_int), ("all_event_masks", c.c_long),
        ("your_event_mask", c.c_long), ("do_not_propagate_mask", c.c_long),
        ("override_redirect", c.c_int), ("screen", c.c_void_p))]


class _MapEvent(c.Structure):
    _fields_ = [("type", c.c_int), ("serial", c.c_ulong), ("send_event", c.c_int),
                ("display", c.c_void_p), ("event", c.c_ulong), ("window", c.c_ulong),
                ("override_redirect", c.c_int)]


class StartupMapObserver:
    def __init__(self, display: str, artifact: Path) -> None:
        library = ctypes.util.find_library("X11")
        if not library:
            raise RuntimeError("first-map observer requires libX11")
        self.x = x = c.CDLL(library)
        ptr, win = c.c_void_p, c.c_ulong
        signatures = {
            "XInitThreads": (c.c_int, []), "XOpenDisplay": (ptr, [c.c_char_p]),
            "XDefaultRootWindow": (win, [ptr]), "XConnectionNumber": (c.c_int, [ptr]),
            "XSelectInput": (c.c_int, [ptr, win, c.c_long]), "XSync": (c.c_int, [ptr, c.c_int]),
            "XPending": (c.c_int, [ptr]), "XNextEvent": (c.c_int, [ptr, ptr]),
            "XGetWindowAttributes": (c.c_int, [ptr, win, ptr]),
            "XGetImage": (ptr, [ptr, win, c.c_int, c.c_int, c.c_uint, c.c_uint, win, c.c_int]),
            "XGetPixel": (win, [ptr, c.c_int, c.c_int]), "XDestroyImage": (c.c_int, [ptr]),
            "XCloseDisplay": (c.c_int, [ptr]), "XSetErrorHandler": (ptr, [ptr]),
        }
        for name, (restype, args) in signatures.items():
            function = getattr(x, name)
            function.restype, function.argtypes = restype, args
        x.XInitThreads()
        self.connection = x.XOpenDisplay(display.encode())
        if not self.connection:
            raise RuntimeError(f"cannot open private display {display}")
        self.x_errors = []
        @c.CFUNCTYPE(c.c_int, ptr, ptr)
        def on_error(_display, event):
            self.x_errors.append("X11 protocol error while observing startup")
            return 0
        self.on_error = on_error
        self.previous_handler = x.XSetErrorHandler(c.cast(on_error, ptr))
        x.XSelectInput(self.connection, x.XDefaultRootWindow(self.connection), 1 << 19)
        x.XSync(self.connection, 0)
        self.artifact = artifact
        self.result = None
        self.error = None
        self.wake, self.stop = socket.socketpair()
        self.thread = threading.Thread(target=self._observe, daemon=True)
        self.thread.start()

    def _observe(self) -> None:
        from PIL import Image
        try:
            x, connection = self.x, self.connection
            with selectors.DefaultSelector() as selector:
                selector.register(x.XConnectionNumber(connection), selectors.EVENT_READ)
                selector.register(self.wake, selectors.EVENT_READ)
                event = c.create_string_buffer(24 * c.sizeof(c.c_long))
                while True:
                    if not x.XPending(connection):
                        if any(key.fileobj is self.wake for key, _ in selector.select()):
                            return
                    while x.XPending(connection):
                        x.XNextEvent(connection, event)
                        mapped = c.cast(event, c.POINTER(_MapEvent)).contents
                        if mapped.type != 19:
                            continue
                        attrs = _Attributes()
                        if not x.XGetWindowAttributes(connection, mapped.window, c.byref(attrs)):
                            continue
                        if attrs.width < 600 or attrs.height < 400 or attrs.map_state != 2:
                            continue
                        target = int(mapped.window)
                        instant = time.monotonic()
                        samples = []
                        while True:
                            observed = time.monotonic()
                            image = x.XGetImage(connection, target, 0, 0, attrs.width, attrs.height,
                                                c.c_ulong(-1).value, 2)
                            if not image or self.x_errors:
                                raise RuntimeError("XGetImage failed after MapNotify")
                            try:
                                sample = Image.new("RGB", (160, 90))
                                pixels = []
                                for y in range(90):
                                    for xcoord in range(160):
                                        pixel = x.XGetPixel(image, xcoord * attrs.width // 160,
                                                            y * attrs.height // 90)
                                        pixels.append(((pixel >> 16) & 255, (pixel >> 8) & 255, pixel & 255))
                                sample.putdata(pixels)
                            finally:
                                x.XDestroyImage(image)
                            colours = len(set(pixels))
                            samples.append({"elapsed": observed - instant, "distinct_colours": colours})
                            if len(samples) == 1:
                                sample.save(self.artifact / "startup-first-map.png")
                            if colours > 20:
                                sample.save(self.artifact / "startup-first-painted.png")
                                self.result = {"window": target, "width": attrs.width,
                                               "height": attrs.height, "map_monotonic": instant,
                                               "first_painted_seconds": observed - instant, "samples": samples,
                                               "first_map": str(self.artifact / "startup-first-map.png"),
                                               "first_painted": str(self.artifact / "startup-first-painted.png")}
                                return
                            if observed - instant > 120:
                                raise RuntimeError("mapped window never presented a varied frame")
                            while x.XPending(connection):
                                x.XNextEvent(connection, event)
                            if any(key.fileobj is self.wake for key, _ in selector.select(0.05)):
                                return
        except Exception as error:
            self.error = f"{type(error).__name__}: {error}"

    def finish(self, timeout: float) -> dict:
        self.thread.join(timeout)
        if self.thread.is_alive():
            raise RuntimeError("no large window mapped before startup deadline")
        if self.error:
            raise RuntimeError(self.error)
        if self.result is None:
            raise RuntimeError("first-map observer stopped without a frame")
        return self.result

    def close(self) -> None:
        if self.thread.is_alive():
            self.stop.send(b"x")
            self.thread.join(timeout=10)
        self.wake.close()
        self.stop.close()
        self.x.XCloseDisplay(self.connection)
        self.x.XSetErrorHandler(self.previous_handler)
