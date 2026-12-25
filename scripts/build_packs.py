#!/usr/bin/env python3
"""Build the optional add-on packs and the packs.toml index for a release.

Run by the release workflow, it needs internet access and nothing but the Python standard library.

  python scripts/build_packs.py --repo OWNER/rewind --tag v1.0.0 --out dist/packs

Produces, in --out:
  voice-runtime.zip    libvosk.dll + its sibling DLLs (flat, from the official Vosk release)
  voice-<id>.zip       one Vosk language model per language (flat)
  theme-<id>.toml      every file in /themes
  effects-<id>.toml    downloadable toggle celebrations
  glass-liquid.toml    the Liquid Glass look, from /addons
  preview-ffmpeg.zip   ffmpeg.exe for hover previews (and trimming), from BtbN/FFmpeg-Builds
  voice-whisper.zip    whisper-server.exe + DLLs + a multilingual model (optional voice check)
  packs.toml           index with a SHA-256 for every file, read by the app (Add-ons page)
"""
import argparse
import hashlib
import io
import pathlib
import shutil
import sys
import tempfile
import urllib.request
import zipfile

VOSK_VERSION = "0.3.45"
VOSK_RUNTIME_URL = f"https://github.com/alphacep/vosk-api/releases/download/v{VOSK_VERSION}/vosk-win64-{VOSK_VERSION}.zip"
RUNTIME_FILES = ["libvosk.dll", "libgcc_s_seh-1.dll", "libstdc++-6.dll", "libwinpthread-1.dll"]

# id -> (display name, model zip name on alphacephei.com). Add more languages here.
LANGUAGES = {
    "en-us": ("English (US)", "vosk-model-small-en-us-0.15"),
    "tr": ("Türkçe", "vosk-model-small-tr-0.3"),
}
MODEL_URL = "https://alphacephei.com/vosk/models/{name}.zip"

# Static GPL build of ffmpeg for Windows; only ffmpeg.exe is repackaged. The SHA-256 in
# packs.toml is computed from our own zip, so a moving "latest" build is fine.
FFMPEG_URL = "https://github.com/BtbN/FFmpeg-Builds/releases/download/latest/ffmpeg-master-latest-win64-gpl.zip"

# Whisper (whisper.cpp) for the optional voice double-check. The model is multilingual, so it
# covers Turkish and English. Both are pinned to exact files: whisper.cpp's "latest" release
# stopped carrying Windows builds, which quietly dropped this add-on from our releases. To
# update, pick a release that has whisper-bin-x64.zip and change the version and its SHA-256.
WHISPER_VERSION = "v1.9.2"
WHISPER_BIN_URL = f"https://github.com/ggml-org/whisper.cpp/releases/download/{WHISPER_VERSION}/whisper-bin-x64.zip"
WHISPER_BIN_SHA256 = "49dcc16de826f20bd53d44f947a1ae49dfa81f86cad67a64d80820cb192d674a"
WHISPER_MODEL_URL = "https://huggingface.co/ggerganov/whisper.cpp/resolve/5359861c739e955e79d9a303bcbc70fb988958b1/ggml-base-q5_1.bin"
WHISPER_MODEL_SHA256 = "422f1ae452ade6f30a004d7e5c6a43195e4433bc370bf23fac9cc591f01a8898"
WHISPER_LICENSE_URL = f"https://raw.githubusercontent.com/ggml-org/whisper.cpp/{WHISPER_VERSION}/LICENSE"

# Celebration painters compiled into the app; a pack simply unlocks them.
EFFECT_STYLES = ["shine", "sparkle", "creeper", "ripple", "confetti", "comet", "bloom", "bolt"]


def fetch(url: str) -> bytes:
    print(f"  downloading {url}", flush=True)
    req = urllib.request.Request(url, headers={"User-Agent": "rewind-pack-builder"})
    with urllib.request.urlopen(req, timeout=300) as r:
        return r.read()


def fetch_pinned(url: str, expected: str) -> bytes:
    """Download a file that must have exactly this SHA-256."""
    data = fetch(url)
    got = hashlib.sha256(data).hexdigest()
    if got != expected:
        raise RuntimeError(f"{url} has SHA-256 {got}, expected {expected}")
    return data


def sha256(path: pathlib.Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as f:
        for chunk in iter(lambda: f.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()


def flat_zip(src_dir: pathlib.Path, dest: pathlib.Path) -> None:
    """Zip the *contents* of src_dir (not the folder itself) with forward-slash names."""
    with zipfile.ZipFile(dest, "w", zipfile.ZIP_DEFLATED, compresslevel=9) as z:
        for p in sorted(src_dir.rglob("*")):
            if p.is_file():
                z.write(p, p.relative_to(src_dir).as_posix())


def toml_str(s: str) -> str:
    return '"' + s.replace("\\", "\\\\").replace('"', '\\"') + '"'


def toml_value(text: str, key: str) -> str:
    """The first top-of-line `key = "value"` in a small TOML file, or an empty string."""
    return next((l.split("=", 1)[1].strip().strip('"') for l in text.splitlines() if l.startswith(key)), "")


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--repo", required=True, help="owner/name of the GitHub repo")
    ap.add_argument("--tag", required=True, help="release tag the assets will be uploaded to")
    ap.add_argument("--out", default="dist/packs")
    ap.add_argument("--themes", default="themes")
    ap.add_argument("--addons", default="addons")
    args = ap.parse_args()

    out = pathlib.Path(args.out)
    out.mkdir(parents=True, exist_ok=True)
    base = f"https://github.com/{args.repo}/releases/download/{args.tag}"
    lines = ["version = 1", ""]

    with tempfile.TemporaryDirectory() as tmp:
        tmp = pathlib.Path(tmp)

        print("Voice runtime")
        z = zipfile.ZipFile(io.BytesIO(fetch(VOSK_RUNTIME_URL)))
        rt = tmp / "runtime"
        rt.mkdir()
        names = {pathlib.PurePosixPath(n).name: n for n in z.namelist()}
        for f in RUNTIME_FILES:
            if f not in names:
                print(f"error: {f} not found in the Vosk release", file=sys.stderr)
                return 1
            (rt / f).write_bytes(z.read(names[f]))
        flat_zip(rt, out / "voice-runtime.zip")
        p = out / "voice-runtime.zip"
        lines += ["[voice_runtime]", f"url = {toml_str(f'{base}/{p.name}')}", f"sha256 = {toml_str(sha256(p))}", f"size_bytes = {p.stat().st_size}", ""]

        for lang, (label, model) in LANGUAGES.items():
            print(f"Voice model {lang}")
            mz = zipfile.ZipFile(io.BytesIO(fetch(MODEL_URL.format(name=model))))
            mdir = tmp / f"model-{lang}"
            mz.extractall(mdir)
            roots = [d for d in mdir.iterdir() if d.is_dir()]
            root = roots[0] if len(roots) == 1 and not (mdir / "am").exists() else mdir
            p = out / f"voice-{lang}.zip"
            flat_zip(root, p)
            lines += ["[[voice]]", f"id = {toml_str(lang)}", f"name = {toml_str(label)}",
                      f"url = {toml_str(f'{base}/{p.name}')}", f"sha256 = {toml_str(sha256(p))}", f"size_bytes = {p.stat().st_size}", ""]

        print("Hover previews (ffmpeg)")
        fz = zipfile.ZipFile(io.BytesIO(fetch(FFMPEG_URL)))
        exe = next((n for n in fz.namelist() if n.endswith("/bin/ffmpeg.exe") or n == "ffmpeg.exe"), None)
        if exe is None:
            print("error: ffmpeg.exe not found in the FFmpeg build", file=sys.stderr)
            return 1
        pdir = tmp / "preview"
        pdir.mkdir()
        (pdir / "ffmpeg.exe").write_bytes(fz.read(exe))
        lic = next((n for n in fz.namelist() if n.endswith("/LICENSE.txt")), None)
        if lic:
            (pdir / "LICENSE.txt").write_bytes(fz.read(lic))
        p = out / "preview-ffmpeg.zip"
        flat_zip(pdir, p)
        lines += ["[preview]", f"url = {toml_str(f'{base}/{p.name}')}", f"sha256 = {toml_str(sha256(p))}", f"size_bytes = {p.stat().st_size}", ""]

        print("Whisper voice check")
        try:
            wz = zipfile.ZipFile(io.BytesIO(fetch_pinned(WHISPER_BIN_URL, WHISPER_BIN_SHA256)))
            server = next((n for n in wz.namelist() if n.lower().endswith("whisper-server.exe")), None)
            if server is None:
                raise RuntimeError("whisper-server.exe not found in the whisper.cpp build")
            folder = server.rsplit("/", 1)[0] + "/" if "/" in server else ""
            wdir = tmp / "whisper"
            wdir.mkdir()
            for n in wz.namelist():
                if n.startswith(folder) and "/" not in n[len(folder):] and n.lower().endswith((".dll", "whisper-server.exe")):
                    (wdir / pathlib.PurePosixPath(n).name).write_bytes(wz.read(n))
            (wdir / "ggml-base-q5_1.bin").write_bytes(fetch_pinned(WHISPER_MODEL_URL, WHISPER_MODEL_SHA256))
            (wdir / "LICENSE.txt").write_bytes(fetch(WHISPER_LICENSE_URL))
            p = out / "voice-whisper.zip"
            flat_zip(wdir, p)
            lines += ["[whisper]", f"url = {toml_str(f'{base}/{p.name}')}", f"sha256 = {toml_str(sha256(p))}", f"size_bytes = {p.stat().st_size}", ""]
        except Exception as e:  # never block a release on the optional add-on
            # The ::warning:: form puts it on the summary page of the GitHub Actions run.
            print(f"::warning::This release has no Whisper add-on: {e}", flush=True)

    effects_file = out / "effects-basic.toml"
    styles = ", ".join(f'"{s}"' for s in EFFECT_STYLES)
    effects_file.write_text(
        "version = 1\n"
        "# Toggle celebrations unlocked by this pack. Painters ship with the app.\n"
        f"styles = [{styles}]\n",
        encoding="utf-8",
    )
    lines += ["[[effects]]", 'id = "basic"', 'name = "Toggle effects"', 'author = "Rewind"',
              f"url = {toml_str(f'{base}/{effects_file.name}')}", f"sha256 = {toml_str(sha256(effects_file))}",
              f"size_bytes = {effects_file.stat().st_size}", ""]

    glass = pathlib.Path(args.addons) / "glass-liquid.toml"
    dest = out / glass.name
    shutil.copyfile(glass, dest)
    text = glass.read_text(encoding="utf-8")
    lines += ["[glass]", 'id = "liquid"', f"name = {toml_str(toml_value(text, 'name') or 'Liquid Glass')}",
              f"author = {toml_str(toml_value(text, 'author'))}",
              f"url = {toml_str(f'{base}/{dest.name}')}", f"sha256 = {toml_str(sha256(dest))}", f"size_bytes = {dest.stat().st_size}", ""]

    for t in sorted(pathlib.Path(args.themes).glob("*.toml")):
        text = t.read_text(encoding="utf-8")
        name = toml_value(text, "name") or t.stem
        author = toml_value(text, "author")
        swatch = toml_value(text, "accent")
        dest = out / f"theme-{t.stem}.toml"
        shutil.copyfile(t, dest)
        lines += ["[[theme]]", f"id = {toml_str(t.stem)}", f"name = {toml_str(name)}", f"author = {toml_str(author)}", f"swatch = {toml_str(swatch)}",
                  f"url = {toml_str(f'{base}/{dest.name}')}", f"sha256 = {toml_str(sha256(dest))}", f"size_bytes = {dest.stat().st_size}", ""]

    (out / "packs.toml").write_text("\n".join(lines), encoding="utf-8")
    print(f"Wrote {len(list(out.iterdir()))} files to {out}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
