import unittest

import numpy as np

import milonga


class MilongaTests(unittest.TestCase):
    def test_noise_and_note(self):
        rate = milonga.RATE
        t = np.arange(6 * rate) / rate
        tone = np.sin(2 * np.pi * 440 * t) + 0.3 * np.sin(2 * np.pi * 880 * t)
        note = 0.08 * (t > 1) * np.exp(-2 * np.maximum(t - 3, 0)) * tone
        noise = np.random.default_rng(42).normal(0, 0.008, len(t))
        clip = np.column_stack([note + noise] * 2).astype("float32")
        clean, dance, _ = milonga.process(clip, 1940)
        for audio in (clean, dance):
            self.assertEqual(audio.shape, clip.shape)
            self.assertTrue(np.isfinite(audio).all())
            np.testing.assert_array_equal(audio[:, 0], audio[:, 1])
        self.assertLess(clean[:rate//2].std(), 0.6 * clip[:rate//2].std())
        self.assertGreater(clean[2*rate:3*rate].std(), 0.9 * note[2*rate:3*rate].std())
        tail = slice(4*rate, 5*rate)
        self.assertLess((clean[tail, 0] - note[tail]).std(), noise[tail].std())

    def test_protection_decays(self):
        power = np.ones((100, 60))
        power[20, :20] = 50
        power[40, :20] = 5
        mask = milonga.protection(power, power)
        self.assertGreater(mask[40, 10], 0.8)
        self.assertGreater(mask[40, 25], mask[40, 50])
        self.assertLess(mask[40, 50], 0.2)

    def test_no_boost_for_missing_bass(self):
        freq = np.fft.rfftfreq(milonga.SIZE, 1 / milonga.RATE)
        power = np.zeros((len(freq), 100))
        power[60] = np.linspace(0.1, 1, 100)
        _, settings = milonga.dance_gain(freq, power, np.zeros_like(power), 1928)
        self.assertEqual(settings["eq_db"]["95"], 0)
        self.assertEqual(settings["eq_db"]["180"], 0)
        self.assertEqual(settings["amount"], 0.65)


if __name__ == "__main__":
    unittest.main()
