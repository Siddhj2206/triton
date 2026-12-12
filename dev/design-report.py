#!/usr/bin/env python3
"""Non-blocking Triton design-system smell report.

Advisory only — never fails CI. Scans `crates/triton/src` and `crates/triton-kit/src`
to highlight layer leaks, possible missing kit/engine primitives, low-usage kit
exports, and active token allowlist exceptions so design audits focus on real
hotspots instead of reading every file.
"""

from __future__ import annotations

import pathlib
import re

ROOT = pathlib.Path(__file__).resolve().parent.parent
TRITON_SRC = ROOT / "crates" / "triton" / "src"
KIT_LIB = ROOT / "crates" / "triton-kit" / "src" / "lib.rs"
REPO_RULES = ROOT / "crates" / "triton" / "tests" / "it" / "repo_rules.rs"


def rust_files(base: pathlib.Path) -> list[pathlib.Path]:
    return sorted(p for p in base.rglob("*.rs") if p.is_file())


def count_patterns(files: list[pathlib.Path], patterns: list[str]) -> list[tuple[int, str]]:
    rx = re.compile("|".join(patterns))
    hits: list[tuple[int, str]] = []
    for path in files:
        text = path.read_text(encoding="utf-8", errors="ignore")
        # Strip inline #[cfg(test)] tail so test fixtures don't skew counts.
        body = text.split("#[cfg(test)]", 1)[0]
        n = len(rx.findall(body))
        if n > 0:
            hits.append((n, str(path.relative_to(TRITON_SRC))))
    hits.sort(key=lambda item: (-item[0], item[1]))
    return hits


def kit_exported_fns() -> list[str]:
    text = KIT_LIB.read_text(encoding="utf-8")
    names: list[str] = []
    for block in re.findall(r"pub use [a-z_]+::\{([^}]+)\};", text, re.S):
        for raw in block.split(","):
            name = raw.strip()
            if name and name[0].islower():
                names.append(name)
    return sorted(set(names))


def allowlist_entries() -> dict[str, list[str]]:
    text = REPO_RULES.read_text(encoding="utf-8")
    out: dict[str, list[str]] = {}
    for name in ("LITERAL_COLOURS", "RAW_FONTS"):
        m = re.search(rf"const {name}:\s*\[&str;\s*\d+\]\s*=\s*\[([^\]]+)\];", text, re.S)
        if m:
            out[name] = re.findall(r'"([^"]+)"', m.group(1))
    return out


def print_top(title: str, hint: str, rows: list[tuple[int, str]], limit: int = 8) -> None:
    print(f"\n== {title} ==")
    print(f"   ({hint})")
    if not rows:
        print("   none")
        return
    for count, rel in rows[:limit]:
        print(f"   {count:3d}  crates/triton/src/{rel}")


def main() -> None:
    files = rust_files(TRITON_SRC)
    print("Triton Design Smell Report (advisory — see docs/hig/audit.md)")

    raw_interactive = count_patterns(
        files,
        [r"\.on_click\(", r"\.hover_bg\(", r"\.press_bg\(", r"\.press_scale\("],
    )
    print_top(
        "Interaction calls in surfaces (including kit builders)",
        "high counts may indicate hand-rolled controls missing from triton-kit",
        raw_interactive,
    )

    raw_overlays = count_patterns(files, [r"\.absolute\("])
    print_top(
        "Raw `.absolute()` positioning in surfaces",
        "repeated overlay/popover math may belong in triton-engine or triton-kit",
        raw_overlays,
    )

    raw_anim = count_patterns(files, [r"\.anim\.animate\(", r"\.anim\.animate_from\("])
    print_top(
        "Direct `anim.animate*` calls in surfaces",
        "repeated micro-interaction plumbing may belong in triton-kit MotionExt",
        raw_anim,
    )

    corpus = "\n".join(
        p.read_text(encoding="utf-8", errors="ignore").split("#[cfg(test)]", 1)[0]
        for p in files
    )
    kit_corpus = "\n".join(
        p.read_text(encoding="utf-8", errors="ignore").split("#[cfg(test)]", 1)[0]
        for p in rust_files(ROOT / "crates" / "triton-kit" / "src")
        if p != KIT_LIB
    )
    kit_counts: list[tuple[int, str]] = []
    for fn_name in kit_exported_fns():
        # Imports and documentation mentions are not widget calls.
        call = rf"(?<!fn )(?<!\.)\b{re.escape(fn_name)}(?:\s*::<[^>]+>)?\s*\("
        triton_refs = len(re.findall(call, corpus))
        # Count internal kit call sites (`fn_name(`), excluding `pub fn fn_name(`.
        kit_calls = len(re.findall(call, kit_corpus))
        refs = triton_refs + kit_calls
        if refs <= 1:
            kit_counts.append((refs, fn_name))
    kit_counts.sort(key=lambda item: (item[0], item[1]))
    print("\n== Low-usage `triton-kit` widget functions (0–1 calls across triton and kit) ==")
    print("   (possible dead exports or over-specialized widgets)")
    if not kit_counts:
        print("   none")
    else:
        for refs, fn_name in kit_counts:
            print(f"   {refs:3d}  triton_kit::{fn_name}")

    print("\n== Active token allowlist exceptions (`repo_rules.rs`) ==")
    print("   (each exception is a hint of a missing design token)")
    for name, entries in allowlist_entries().items():
        print(f"   {name} ({len(entries)}): {', '.join(entries)}")


if __name__ == "__main__":
    main()
