"""
Regenerates crates/games/src/nvidia/driver-settings.json from NVIDIA's NvApiDriverSettings.h.

The driver itself can say what a setting is called and which values it accepts, but not what
those values mean: ask it about "Power management mode" and it answers 0, 1, 2, 3, 4, 5. The
names for those numbers are in NVIDIA's public NVAPI SDK, in NvApiDriverSettings.h, which NVIDIA
publishes under the MIT licence. This turns that header into a small table the inspector embeds.

Run it when NVIDIA ships a new SDK:

    curl -L -o NvApiDriverSettings.h https://raw.githubusercontent.com/NVIDIA/nvapi/main/NvApiDriverSettings.h
    python scripts/gen-nvidia-labels.py NvApiDriverSettings.h

Only the standard library, and nothing from the header is executed: it is read as text.
"""

import json
import re
import sys
from pathlib import Path

OUT = Path(__file__).resolve().parent.parent / "crates" / "games" / "src" / "nvidia" / "driver-settings.json"

# Members that describe the enum rather than being a value of it.
BOOKKEEPING = ("NUM_VALUES", "DEFAULT", "MIN", "MAX")


def is_field_helper(suffix: str) -> bool:
    """A bit mask or shift count describing a packed field, not a value anybody sets."""
    return suffix in ("MASK", "SHIFT") or suffix.endswith("_MASK") or suffix.endswith("_SHIFT")


def label(suffix: str) -> str:
    words = suffix.replace("_", " ").strip().lower()
    return words[:1].upper() + words[1:] if words else suffix


def number(text: str):
    text = text.strip().rstrip("uUlL")
    try:
        return int(text, 16) if text.lower().startswith("0x") else int(text)
    except ValueError:
        return None


def main(header_path: str) -> None:
    text = Path(header_path).read_text(encoding="utf-8", errors="replace")

    copyright_line = re.search(r"SPDX-FileCopyrightText:\s*(.+?)\s*\*\|", text)
    names = dict(re.findall(r'#define\s+(\w+?)_STRING\s+L"((?:[^"\\]|\\.)*)"', text))

    setting_block = re.search(r"enum\s+ESetting\s*\{(.*?)\};", text, re.S)
    if not setting_block:
        sys.exit("no ESetting enum found; is this NvApiDriverSettings.h?")
    ids = {}
    for prefix, value in re.findall(r"(\w+?)_ID\s*=\s*(0x[0-9A-Fa-f]+)", setting_block.group(1)):
        ids[prefix] = int(value, 16)

    settings = {}
    for prefix, body in re.findall(r"enum\s+EValues_(\w+)\s*\{(.*?)\};", text, re.S):
        if prefix not in ids:
            continue

        values = {}
        default = None
        bounds = {}
        for member, value in re.findall(r"(\w+)\s*=\s*([^,\n]+)", body):
            if not member.startswith(prefix + "_"):
                continue
            suffix = member[len(prefix) + 1:]
            if member == prefix + "_DEFAULT":
                alias = value.strip()
                default = number(alias)
                if default is None and alias.startswith(prefix + "_"):
                    default = ("alias", alias)
                continue
            if suffix in ("MIN", "MAX"):
                # The declared range. A setting that has one takes a number -- frames per
                # second, frames queued -- rather than one of a list of codes.
                n = number(value)
                if n is not None:
                    bounds[suffix] = n
                continue
            if suffix in BOOKKEEPING or is_field_helper(suffix):
                continue
            n = number(value)
            if n is None:
                continue  # an alias for another member; the first name wins
            values.setdefault(n, label(suffix))

        if isinstance(default, tuple):
            target = re.search(rf"{default[1]}\s*=\s*([^,\n]+)", body)
            default = number(target.group(1)) if target else None

        entry = {"name": names.get(prefix, prefix)}
        if values:
            entry["values"] = {f"{k & 0xFFFFFFFF:08X}": v for k, v in sorted(values.items())}
        if default is not None:
            entry["default"] = f"{default & 0xFFFFFFFF:08X}"
        if "MIN" in bounds and "MAX" in bounds and bounds["MIN"] <= bounds["MAX"]:
            entry["min"] = f"{bounds['MIN'] & 0xFFFFFFFF:08X}"
            entry["max"] = f"{bounds['MAX'] & 0xFFFFFFFF:08X}"
        settings[f"{ids[prefix]:08X}"] = entry

    # Settings with a name but no value enum still deserve their name.
    for prefix, setting_id in ids.items():
        key = f"{setting_id:08X}"
        if key not in settings and prefix in names:
            settings[key] = {"name": names[prefix]}

    document = {
        "source": "NvApiDriverSettings.h from the NVIDIA NVAPI SDK, https://github.com/NVIDIA/nvapi",
        "copyright": copyright_line.group(1) if copyright_line else "NVIDIA CORPORATION & AFFILIATES",
        "license": "MIT",
        "generatedBy": "scripts/gen-nvidia-labels.py",
        "settings": dict(sorted(settings.items())),
    }

    OUT.write_text(json.dumps(document, indent=2, ensure_ascii=False) + "\n", encoding="utf-8", newline="\n")
    labelled = sum(1 for s in settings.values() if "values" in s)
    print(f"wrote {OUT}: {len(settings)} settings, {labelled} with value names")


if __name__ == "__main__":
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    main(sys.argv[1])
