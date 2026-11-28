"""Builds the demo video's soundtrack from demo/timeline.json.

Everything is made here, so nothing needs a licence: an original 120 BPM
music bed synthesised with numpy, sound effects synthesised the same way, and
a voiceover from Kokoro (Apache-2.0, runs locally). The music ducks under the
voice. Output: demo/out/soundtrack.wav (48 kHz stereo).

    python demo/audio/build.py [--no-vo] [--models DIR]

The voice needs `pip install kokoro-onnx soundfile scipy numpy` and the two
model files from https://github.com/thewh1teagle/kokoro-onnx/releases
(kokoro-v1.0.int8.onnx, voices-v1.0.bin) in --models (default demo/audio/models).
"""

import argparse
import json
import pathlib

import numpy as np
import soundfile as sf
from scipy import signal

SR = 48000
HERE = pathlib.Path(__file__).resolve().parent
DEMO = HERE.parent
rng = np.random.default_rng(7)


def midi(m):
    return 440.0 * 2 ** ((m - 69) / 12)


def t_of(n):
    return np.arange(n) / SR


def place(buf, x, at, gain=1.0, pan=0.0):
    """Mix mono or stereo x into stereo buf at time `at` (s)."""
    i = int(round(at * SR))
    if i >= len(buf):
        return
    if x.ndim == 1 and buf.ndim == 2:
        left, right = np.cos((pan + 1) * np.pi / 4), np.sin((pan + 1) * np.pi / 4)
        x = np.stack([x * left * 1.414, x * right * 1.414], 1)
    n = min(len(x), len(buf) - i)
    buf[i:i + n] += x[:n] * gain


def lp(x, hz, order=2):
    return signal.sosfilt(signal.butter(order, hz, "low", fs=SR, output="sos"), x, axis=0)


def hp(x, hz, order=2):
    return signal.sosfilt(signal.butter(order, hz, "high", fs=SR, output="sos"), x, axis=0)


def bp(x, lo, hi, order=2):
    return signal.sosfilt(signal.butter(order, [lo, hi], "band", fs=SR, output="sos"), x, axis=0)


def sweep_filter(x, kind, f0, f1, block=256):
    """Time-varying filter: cutoff glides exponentially from f0 to f1 over x."""
    out = np.zeros_like(x)
    zi = None
    n = len(x)
    for s in range(0, n, block):
        k = s / max(1, n - 1)
        f = f0 * (f1 / f0) ** k
        sos = signal.butter(2, min(f, SR / 2 - 100), kind, fs=SR, output="sos")
        if zi is None:
            zi = np.zeros((sos.shape[0], 2) + x.shape[1:])
        out[s:s + block], zi = signal.sosfilt(sos, x[s:s + block], axis=0, zi=zi)
    return out


def saw(f, n, phase=0.0):
    return 2 * ((t_of(n) * f + phase) % 1.0) - 1


def adsr(n, a=0.01, d=0.1, s=0.7, r=0.2):
    e = np.ones(n) * s
    na, nd, nr = int(a * SR), int(d * SR), int(r * SR)
    na = min(na, n)
    e[:na] = np.linspace(0, 1, na)
    if na + nd < n:
        e[na:na + nd] = np.linspace(1, s, nd)
    if nr < n:
        e[-nr:] *= np.linspace(1, 0, nr)
    return e


def reverb_ir(seconds=2.4, decay=0.9):
    n = int(seconds * SR)
    t = t_of(n)
    ir = rng.standard_normal((n, 2)) * np.exp(-t / decay)[:, None]
    ir = lp(ir, 6000)
    ir[: int(0.012 * SR)] = 0  # pre-delay
    return ir / np.sqrt((ir ** 2).sum(0))


def reverb(x, wet=0.25, seconds=2.4, decay=0.9):
    ir = reverb_ir(seconds, decay)
    if x.ndim == 1:
        x = np.stack([x, x], 1)
    y = np.stack([signal.fftconvolve(x[:, c], ir[:, c])[: len(x)] for c in range(2)], 1)
    return x * (1 - wet) + y * wet * 3


# ---------------------------------------------------------------- music ----

CHORDS = [  # vi - IV - I - V in C, one per bar
    (45, [57, 60, 64]),  # Am
    (41, [53, 57, 60]),  # F
    (48, [55, 60, 64]),  # C
    (43, [55, 59, 62]),  # G
]
LEAD = [  # (beat in bar, midi, beats) - an original motif for the last section
    [(0, 76, 1.5), (1.5, 74, 0.5), (2, 72, 2)],
    [(0, 72, 1.5), (1.5, 69, 0.5), (2, 72, 2)],
    [(0, 76, 1), (1, 79, 1), (2, 76, 2)],
    [(0, 74, 1.5), (1.5, 71, 0.5), (2, 74, 2)],
]


def kick():
    n = int(0.45 * SR)
    t = t_of(n)
    f = 44 + 100 * np.exp(-t * 28)
    ph = 2 * np.pi * np.cumsum(f) / SR
    x = np.sin(ph) * np.exp(-t * 7)
    x[: int(0.004 * SR)] += rng.standard_normal(int(0.004 * SR)) * 0.3
    return np.tanh(x * 1.6)


def clap():
    n = int(0.35 * SR)
    t = t_of(n)
    env = np.exp(-t * 18)
    for d in (0.0, 0.011, 0.022):
        i = int(d * SR)
        env[i:i + int(0.006 * SR)] += 0.8
    return bp(rng.standard_normal(n), 900, 3200) * env * 0.9


def hat(open_=False):
    n = int((0.18 if open_ else 0.05) * SR)
    return hp(rng.standard_normal(n), 7500) * np.exp(-t_of(n) * (14 if open_ else 70))


def pluck(f, dur=0.3):
    n = int(dur * SR)
    x = 0.6 * saw(f, n) + 0.4 * np.sign(np.sin(2 * np.pi * f * t_of(n)))
    x = lp(x, 2600) * np.exp(-t_of(n) * 9)
    return x * adsr(n, 0.002, 0.05, 1, 0.03)


def pad_chord(notes, dur):
    n = int(dur * SR)
    x = np.zeros((n, 2))
    for m in notes:
        for k, cents in enumerate((-9, 0, 8)):
            f = midi(m) * 2 ** (cents / 1200)
            v = saw(f, n, phase=rng.random())
            x[:, k % 2] += v * 0.5
            x[:, (k + 1) % 2] += v * 0.25
        x += (np.sin(2 * np.pi * midi(m - 12) * t_of(n)) * 0.25)[:, None]
    return x * adsr(n, 0.35, 0.4, 0.8, 0.6)[:, None] / len(notes)


def lead_note(f, dur):
    n = int(dur * SR)
    t = t_of(n)
    vib = 1 + 0.004 * np.sin(2 * np.pi * 5.5 * t) * np.clip(t / 0.3, 0, 1)
    ph = 2 * np.pi * np.cumsum(f * vib) / SR
    x = (2 / np.pi) * np.arcsin(np.sin(ph)) * 0.7 + np.sin(2 * ph) * 0.15
    return lp(x, 3500) * adsr(n, 0.02, 0.15, 0.75, 0.12)


def music(T, m):
    dur = T + 2
    n = int(dur * SR)
    bar = 2.0
    beat = 0.5
    drop, (bd0, bd1), lift, final = m["dropAt"], m["breakdown"], m["liftAt"], m["finalChord"]

    pad = np.zeros((n, 2))
    arp = np.zeros((n, 2))
    bass = np.zeros(n)
    drums = np.zeros((n, 2))
    lead = np.zeros((n, 2))
    kicks = []

    nbars = int(final / bar)
    for b in range(nbars + 1):
        t0 = b * bar
        root, notes = CHORDS[b % 4]
        last = t0 >= final
        place(pad, pad_chord(notes, (4.0 if last else bar + 0.6)), t0, 1.0)
        if last:
            place(bass, np.sin(2 * np.pi * midi(root) * t_of(int(3 * SR))) * adsr(int(3 * SR), 0.01, 0.3, 0.6, 2.0), t0, 0.9)
            place(drums, kick(), t0, 1.0)
            kicks.append(t0)
            place(arp, pluck(midi(notes[0] + 12), 1.5), t0, 0.5, -0.3)
            place(arp, pluck(midi(notes[2] + 12), 1.5), t0 + 0.02, 0.5, 0.3)
            break
        full = t0 >= drop
        breakdown = bd0 <= t0 < bd1
        # Arp: 16ths over the chord, from the start (it is the hook of the bed).
        tones = notes + [notes[0] + 12]
        pattern = [0, 2, 1, 3, 2, 1, 0, 2, 1, 3, 2, 3, 0, 2, 1, 2]
        for i in range(16):
            at = t0 + i * beat / 4
            g = (0.32 if full else 0.22) * (1.0 if i % 4 == 0 else 0.7)
            place(arp, pluck(midi(tones[pattern[i]] + 12), 0.25), at, g, -0.35 if i % 2 else 0.35)
        if not full:
            continue
        # Bass: 8ths on the root, octave jump on the last one.
        for i in range(8):
            at = t0 + i * beat / 2
            f = midi(root + (12 if i == 7 else 0))
            k = int(0.24 * SR)
            x = np.sin(2 * np.pi * f * t_of(k)) + 0.3 * np.sin(4 * np.pi * f * t_of(k))
            place(bass, np.tanh(x * 1.3) * adsr(k, 0.005, 0.08, 0.7, 0.05), at, 0.0 if breakdown and i % 2 else 0.55)
        # Drums.
        for i in range(4):
            at = t0 + i * beat
            if not breakdown:
                place(drums, kick(), at, 0.95)
                kicks.append(at)
            if i in (1, 3):
                place(drums, clap(), at, 0.0 if breakdown else 0.45, 0.05)
            place(drums, hat(i == 3 and b % 2 == 1), at + beat / 2, 0.16 if not breakdown else 0.08, 0.3)
            place(drums, hat(), at, 0.07, -0.3)
        if t0 >= lift:
            for beat_at, mm, beats in LEAD[b % 4]:
                place(lead, lead_note(midi(mm), beats * beat * 0.95), t0 + beat_at * beat, 0.22, 0.1)

    # Intro: the pad and arp open up from a closed filter into the drop.
    i = int(drop * SR)
    pad[:i] = sweep_filter(pad[:i], "low", 350, 2200)
    arp[:i] = sweep_filter(arp[:i], "low", 600, 3200)
    pad = lp(pad, 2400)

    # Riser into the drop and the lift.
    for at in (drop - 1.5, lift - 1.5):
        k = int(1.5 * SR)
        r = sweep_filter(rng.standard_normal(k), "high", 400, 6000) * np.linspace(0, 1, k) ** 2
        place(drums, r, at, 0.18)

    # Sidechain: everything melodic breathes with the kick.
    sc = np.ones(n)
    k = int(0.3 * SR)
    shape = 1 - 0.55 * np.exp(-t_of(k) / 0.09)
    for at in kicks:
        j = int(at * SR)
        sc[j:j + k] = np.minimum(sc[j:j + k], shape[: max(0, min(k, n - j))])
    melodic = pad * 0.55 + arp * 0.5 + lead
    melodic = reverb(melodic, 0.3, 2.6, 1.0) * sc[:, None]
    bass = lp(bass, 900)[:, None] * sc[:, None] * np.array([[1, 1]])
    out = melodic + bass * 0.6 + reverb(drums, 0.12, 1.2, 0.35)
    return out[: int(T * SR)]


# ------------------------------------------------------------------ sfx ----

def sfx(kind):
    if kind in ("whoosh", "whoosh-small", "swish"):
        dur = {"whoosh": 0.8, "whoosh-small": 0.5, "swish": 0.35}[kind]
        k = int(dur * SR)
        x = rng.standard_normal(k)
        x = sweep_filter(x, "low", 500, 7000) if kind == "swish" else sweep_filter(x, "low", 300, 5000)
        env = np.sin(np.pi * np.linspace(0, 1, k) ** 0.7) ** 2
        y = hp(x * env, 150)
        pan = np.linspace(-0.7, 0.7, k)
        st = np.stack([y * np.cos((pan + 1) * np.pi / 4), y * np.sin((pan + 1) * np.pi / 4)], 1) * 1.4
        return reverb(st, 0.25, 1.2, 0.4) * {"whoosh": 0.55, "whoosh-small": 0.35, "swish": 0.25}[kind]
    if kind in ("impact", "impact-light"):
        k = int(2.0 * SR)
        t = t_of(k)
        f = 34 + 70 * np.exp(-t * 16)
        boom = np.sin(2 * np.pi * np.cumsum(f) / SR) * np.exp(-t * 2.6)
        crash = hp(rng.standard_normal(k), 3000) * np.exp(-t * 5) * 0.35
        shimmer = sum(np.sin(2 * np.pi * midi(m) * t) for m in (81, 88, 93)) * np.exp(-t * 2.2) * 0.04
        y = np.tanh((boom + crash + shimmer) * 1.4)
        return reverb(y, 0.35, 2.4, 0.9) * (0.3 if kind == "impact" else 0.16)
    if kind == "pop":
        k = int(0.09 * SR)
        t = t_of(k)
        f = 700 + 900 * np.exp(-t * 40)
        return np.sin(2 * np.pi * np.cumsum(f) / SR) * np.exp(-t * 45) * 0.22
    if kind == "click":
        k = int(0.09 * SR)
        y = np.zeros(k)
        for at, g in ((0.0, 1.0), (0.055, 0.6)):
            j = int(at * SR)
            m = int(0.006 * SR)
            y[j:j + m] += hp(rng.standard_normal(m), 2500) * np.exp(-t_of(m) * 900) * g
            y[j:j + m] += np.sin(2 * np.pi * 3200 * t_of(m)) * np.exp(-t_of(m) * 700) * g * 0.6
        return y * 0.5
    if kind == "chime":
        k = int(1.6 * SR)
        t = t_of(k)
        y = np.zeros(k)
        for at, m in ((0.0, 88), (0.12, 95)):
            j = int(at * SR)
            tt = t[: k - j]
            for p, g in ((1, 1), (2.76, 0.3), (5.4, 0.1)):
                y[j:] += np.sin(2 * np.pi * midi(m) * p * tt) * np.exp(-tt * (3 + p)) * g
        return reverb(y * 0.12, 0.4, 2.0, 0.8)
    if kind == "glitch":
        k = int(0.35 * SR)
        y = np.zeros(k)
        for s in range(0, k, int(0.035 * SR)):
            m = int(0.02 * SR)
            f = rng.choice([300, 600, 1200, 2400])
            y[s:s + m] += np.sign(np.sin(2 * np.pi * f * t_of(m)))[: len(y[s:s + m])] * 0.5
        return lp(y, 5000) * 0.12
    if kind == "riser":
        k = int(1.0 * SR)
        t = t_of(k)
        f = 200 * 2 ** (t * 2.5)
        y = np.sin(2 * np.pi * np.cumsum(f) / SR) * 0.3 + sweep_filter(rng.standard_normal(k), "high", 500, 8000) * 0.5
        return reverb(y * np.linspace(0, 1, k) ** 2 * 0.3, 0.3, 1.5, 0.6)
    raise ValueError(kind)


# ---------------------------------------------------------------- voice ----

def voice(cfg, models):
    from kokoro_onnx import Kokoro

    k = Kokoro(str(models / "kokoro-v1.0.int8.onnx"), str(models / "voices-v1.0.bin"))
    clips = []
    for at, text in cfg["lines"]:
        s, sr = k.create(text, voice=cfg["voice"], speed=cfg["speed"], lang="en-us")
        s = signal.resample_poly(s, SR, sr)
        s = hp(s, 90)
        # Gentle presence lift and a soft limiter.
        s = s + 0.25 * bp(s, 2500, 6000)
        s = np.tanh(s / np.max(np.abs(s)) * 1.3) * 0.8
        clips.append((at, s))
        print(f"  voice {at:5.2f}-{at + len(s) / SR:5.2f}  {text}")
    return clips


# ------------------------------------------------------------------ mix ----

def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--no-vo", action="store_true")
    ap.add_argument("--stems", action="store_true", help="also write the music, effects and voice separately")
    ap.add_argument("--models", default=str(HERE / "models"))
    ap.add_argument("--out", default=str(DEMO / "out" / "soundtrack.wav"))
    a = ap.parse_args()
    tl = json.loads((DEMO / "timeline.json").read_text())
    T = tl["duration"]
    n = int(T * SR)

    print("music…")
    mus = music(T, tl["music"])
    print("sound effects…")
    fx = np.zeros((n, 2))
    for at, kind in tl["sfx"]:
        place(fx, sfx(kind), at)

    vo = np.zeros((n, 2))
    if not a.no_vo:
        print("voice…")
        for at, s in voice(tl["vo"], pathlib.Path(a.models)):
            place(vo, s, at)

    # Duck the music under the voice (smoothed, with a little look-ahead).
    env = np.abs(vo[:, 0])
    win = int(0.25 * SR)
    env = np.convolve(env, np.ones(win) / win, "same")
    active = np.clip(env / 0.02, 0, 1)
    duck = 1 - 0.5 * np.convolve(active, np.ones(win) / win, "same")
    mus = mus / np.max(np.abs(mus)) * 0.5

    mus = mus * duck[:, None]
    fx = fx * 0.8
    vo = vo * 0.9
    if a.stems:
        for nm, x in (("music", mus), ("sfx", fx), ("voice", vo)):
            sf.write(str(pathlib.Path(a.out).with_name(f"stem-{nm}.wav")), x.astype(np.float32), SR)
    mix = mus + fx + vo
    fade = int(1.5 * SR)
    mix[-fade:] *= np.linspace(1, 0, fade)[:, None] ** 2
    mix = np.tanh(mix * 1.1) / np.tanh(1.1)
    pathlib.Path(a.out).parent.mkdir(parents=True, exist_ok=True)
    sf.write(a.out, mix.astype(np.float32), SR)
    print(f"Wrote {a.out}")


if __name__ == "__main__":
    main()
