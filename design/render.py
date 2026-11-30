#!/usr/bin/env python3
"""render.py <out-dir> <Board>...

Strip a design board's scripts so it can be opened as one plain HTML file.
"""

import pathlib
import re
import sys

boards = pathlib.Path(__file__).resolve().parent / "boards"
out = pathlib.Path(sys.argv[1])
out.mkdir(parents=True, exist_ok=True)
for name in sys.argv[2:]:
    html = (boards / f"{name}.dc.html").read_text()
    html = re.sub(r"<script[\s\S]*?</script>", "", html)
    html = re.sub(r"</?(x-dc|helmet)[^>]*>", "", html)
    html = html.replace("./assets/", "assets/").replace("assets/", f"{boards}/assets/")
    (out / f"{name}.html").write_text(html)
    print(out / f"{name}.html")
