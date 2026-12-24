"""One-shot libatspi bridge. Only the requested range goes to the parent."""

import json
import math
import sys

import gi

gi.require_version("Atspi", "2.0")
from gi.repository import Atspi as A


def fail(reason):
    print(json.dumps({"Err": reason}))
    raise SystemExit


def guard(obj):
    attrs = obj.get_attributes() or {}
    if obj.get_role() == A.Role.PASSWORD_TEXT or any(
        key in ("password", "sensitive", "protected")
        or value.lower() in ("password", "credit-card", "one-time-code")
        for key, value in attrs.items()
    ):
        fail("forbidden")


def children(obj):
    for i in range(min(obj.get_child_count(), 512)):
        child = obj.get_child_at_index(i)
        if child:
            yield child


def selected(root):
    stack = [root]
    found = None
    for _ in range(1024):
        if not stack:
            return found
        node = stack.pop()
        guard(node)
        if node.is_text() and node.get_n_selections():
            if found or node.get_n_selections() != 1:
                fail("unsupported")
            found = node
        stack.extend(children(node))
    fail("unsupported")


def run():
    pid, unit = int(sys.argv[1]), json.loads(sys.argv[2])
    apps = [a for a in children(A.get_desktop(0)) if a.get_process_id() == pid]
    if len(apps) != 1:
        fail("unsupported")
    windows = list(children(apps[0]))
    if len(windows) != 1:
        fail("unsupported")
    obj = windows[0]
    meta = {}
    source = "atspi"
    if unit == "selection":
        obj = selected(obj)
        if not obj:
            fail("no_target")
        span = A.Text.get_selection(obj, 0)
        if (
            span.end_offset <= span.start_offset
            or span.end_offset - span.start_offset > 65536
        ):
            fail("no_target")
        text = A.Text.get_text(obj, span.start_offset, span.end_offset)
        if obj.get_role() == A.Role.TERMINAL:
            source = "primary"
    else:
        lx, ly, gx, gy = map(float, sys.argv[3:])
        x, y, coords = math.floor(lx), math.floor(ly), A.CoordType.WINDOW
        for _ in range(32):
            guard(obj)
            if not obj.is_component():
                fail("unsupported")
            child = obj.get_accessible_at_point(x, y, coords)
            if not child or child == obj:
                break
            obj = child
        else:
            fail("unsupported")
        if (
            unit == "word"
            and obj.get_role() in (A.Role.IMAGE, A.Role.CANVAS)
            and not obj.is_text()
            and not obj.get_child_count()
        ):
            r = obj.get_extents(coords)
            print(
                json.dumps(
                    {
                        "image": dict(
                            x=gx - lx + r.x,
                            y=gy - ly + r.y,
                            width=r.width,
                            height=r.height,
                        )
                    }
                )
            )
            return
        if not obj.is_text():
            fail("unsupported")
        offset = obj.get_offset_at_point(x, y, coords)
        if offset < 0 or offset >= obj.get_character_count():
            fail("no_target")
        rect = obj.get_character_extents(offset, coords)
        if not (
            rect.x <= lx < rect.x + rect.width and rect.y <= ly < rect.y + rect.height
        ):
            fail("no_target")
        if not A.Text.get_text(obj, offset, offset + 1).strip():
            fail("no_target")
        span = obj.get_string_at_offset(
            offset, getattr(A.TextGranularity, unit.upper())
        )
        if not span or not span.start_offset <= offset < span.end_offset:
            fail("no_target")
        text = span.content
        if unit == "word":
            text = text.strip()
        meta["bounds"] = dict(
            x=gx - lx + rect.x, y=gy - ly + rect.y, width=rect.width, height=rect.height
        )
    meta["role"] = obj.get_role_name()
    print(json.dumps({"Ok": dict(text=text, source=source, metadata=meta)}))


if __name__ == "__main__":
    try:
        run()
    except Exception:
        fail("extraction")
