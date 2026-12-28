"""Sound for the tests: WAV files, and noise that is cut up like speech."""

import io, math, random, struct, wave


def wav(samples, rate=16000):
    out = io.BytesIO()
    with wave.open(out, "wb") as w:
        w.setnchannels(1)
        w.setsampwidth(2)
        w.setframerate(rate)
        w.writeframes(b"".join(struct.pack("<h", int(s * 32767)) for s in samples))
    return out.getvalue()


def speech_like(rate=48000):
    """Bursts of loud noise with pauses, which the page cuts into passages."""
    random.seed(1)
    burst = [random.uniform(-0.5, 0.5) * abs(math.sin(i / rate * 12)) for i in range(int(rate * 0.8))]
    return wav([0.0] * (rate // 2) + burst + [0.0] * int(rate * 1.5), rate)
