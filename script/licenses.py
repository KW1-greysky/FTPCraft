#!/usr/bin/env python3
"""Check that every dependency's licence expression only uses allowed SPDX identifiers."""
import json, re, subprocess, sys
ALLOWED = {"MIT", "Apache-2.0", "BSD-2-Clause", "BSD-3-Clause", "ISC", "Zlib", "Unicode-3.0", "Unicode-DFS-2016",
           "BSL-1.0", "0BSD", "Unlicense", "CC0-1.0", "MPL-2.0", "OFL-1.1", "Ubuntu-font-1.0", "Apache-2.0 WITH LLVM-exception",
           "CDLA-Permissive-2.0", "LicenseRef-UFL-1.0"}
meta = json.loads(subprocess.check_output(["cargo", "metadata", "--format-version", "1", "--locked"]))
bad = []
for p in meta["packages"]:
    if p["source"] is None:
        continue
    lic = p.get("license") or ""
    # OR: at least one alternative fully allowed; AND/WITH: all parts allowed.
    alts = [a.strip(" ()") for a in re.split(r"\s+OR\s+|/", lic)]
    ok = any(all(part.strip(" ()") in ALLOWED for part in re.split(r"\s+AND\s+", alt)) or alt in ALLOWED for alt in alts if alt)
    if not ok:
        bad.append(f'{p["name"]} {p["version"]}: {lic or "(none)"}')
print("\n".join(bad) if bad else "all licences allowed")
sys.exit(1 if bad else 0)
