import os
import subprocess
import tempfile
import unittest

from pydantic import ValidationError

from luna.app import ProcessRequest, _evaluate_video_reencode
from luna.clipper.clipper import (
    _build_gaming_filter_complex,
    _build_podcast_split_filter_complex,
    _probe_dims,
    _target_output_dims,
    normalize_layout_mode,
)


class TestLayoutModes(unittest.TestCase):
    def test_normalize_layout_mode(self):
        self.assertEqual(normalize_layout_mode(None), "standard")
        self.assertEqual(normalize_layout_mode(""), "standard")
        self.assertEqual(normalize_layout_mode("standard"), "standard")
        self.assertEqual(normalize_layout_mode("Gaming"), "gaming")
        self.assertEqual(normalize_layout_mode(" PODCAST "), "podcast")
        self.assertEqual(normalize_layout_mode("unknown"), "standard")

    def test_process_request_layout_mode_normalization(self):
        # Gaming on original Full Video upgrades to 9:16 + face detect
        req_gaming = ProcessRequest(
            url="https://youtu.be/dQw4w9WgXcQ",
            action="type_yt_video",
            aspect_ratio="original",
            layout_mode="gaming",
        )
        self.assertEqual(req_gaming.layout_mode, "gaming")
        self.assertEqual(req_gaming.aspect_ratio, "9:16")
        self.assertTrue(req_gaming.use_face_detect)

        # Podcast on 16:9 AI Clip upgrades to 9:16 + face detect
        req_podcast = ProcessRequest(
            url="https://youtu.be/dQw4w9WgXcQ",
            action="type_yt_ai_clip",
            aspect_ratio="16:9",
            layout_mode="podcast",
        )
        self.assertEqual(req_podcast.layout_mode, "podcast")
        self.assertEqual(req_podcast.aspect_ratio, "9:16")
        self.assertTrue(req_podcast.use_face_detect)

        # Standard preserves existing behavior
        req_std = ProcessRequest(
            url="https://youtu.be/dQw4w9WgXcQ",
            action="type_yt_video",
            aspect_ratio="original",
            use_face_detect=True,
        )
        self.assertEqual(req_std.layout_mode, "standard")
        self.assertEqual(req_std.aspect_ratio, "original")
        self.assertFalse(req_std.use_face_detect)

        # Invalid layout_mode fails validation
        with self.assertRaises(ValidationError):
            ProcessRequest(
                url="https://youtu.be/dQw4w9WgXcQ",
                action="type_yt_video",
                layout_mode="cinema",
            )

    def test_evaluate_video_reencode_for_special_layouts(self):
        needs, _, _ = _evaluate_video_reencode(
            "nonexistent.mp4", ratio="original", fps="auto", layout_mode="gaming"
        )
        self.assertTrue(needs)

        needs_pod, _, _ = _evaluate_video_reencode(
            "nonexistent.mp4", ratio="original", fps="auto", layout_mode="podcast"
        )
        self.assertTrue(needs_pod)

        needs_std, _, _ = _evaluate_video_reencode(
            "nonexistent.mp4", ratio="original", fps="auto", layout_mode="standard"
        )
        self.assertFalse(needs_std)

    def test_gaming_and_podcast_filtergraphs_execute_in_ffmpeg(self):
        out_w, out_h = _target_output_dims(1920, 1080, "9:16")
        self.assertEqual((out_w, out_h), (1080, 1920))

        gaming_fc = _build_gaming_filter_complex(1920, 1080, out_w, out_h, (40, 680, 520, 340))
        self.assertIn("[cam_top][game_bot]vstack=inputs=2[vout]", gaming_fc)

        podcast_fc = _build_podcast_split_filter_complex(
            1920, 1080, out_w, out_h, (120, 100, 820, 740), (980, 100, 820, 740)
        )
        self.assertIn("[pod_top][pod_bot]vstack=inputs=2[vout]", podcast_fc)

        # Real FFmpeg render smoke test on a 0.2s synthetic 1920x1080 video
        with tempfile.TemporaryDirectory() as tmp:
            src = os.path.join(tmp, "src.mp4")
            out_gaming = os.path.join(tmp, "gaming.mp4")
            out_podcast = os.path.join(tmp, "podcast.mp4")

            subprocess.run(
                [
                    "ffmpeg", "-y", "-v", "error",
                    "-f", "lavfi", "-i", "testsrc=duration=0.2:size=1920x1080:rate=30",
                    "-c:v", "libx264", "-preset", "ultrafast", "-pix_fmt", "yuv420p",
                    src,
                ],
                check=True,
                timeout=20,
            )

            for fc, out_path in ((gaming_fc, out_gaming), (podcast_fc, out_podcast)):
                subprocess.run(
                    [
                        "ffmpeg", "-y", "-v", "error",
                        "-i", src,
                        "-filter_complex", fc,
                        "-map", "[vout]",
                        "-c:v", "libx264", "-preset", "ultrafast", "-pix_fmt", "yuv420p",
                        out_path,
                    ],
                    check=True,
                    timeout=30,
                )
                w, h, _ = _probe_dims(out_path)
                self.assertEqual((w, h), (1080, 1920))

    def test_studio_subtitle_styles_generate_valid_ass(self):
        from luna import studio_service

        cues = [
            {"start": 0.2, "end": 2.4, "text": "Akhirnya berhasil bawa kabur pesawat jet"},
            {"start": 2.5, "end": 4.0, "text": "Gila banget"},
        ]
        self.assertFalse(studio_service.is_active_subtitle_style("off"))
        self.assertFalse(studio_service.is_active_subtitle_style("none"))

        for style in ("selene", "pulse", "neon", "box", "editorial"):
            self.assertTrue(studio_service.is_active_subtitle_style(style))
            ass_text = studio_service._build_studio_subtitle_ass(
                cues, 0.0, 5.0, 1080, 1920, 1.0, 50.0, 78.0, style=style
            )
            self.assertIn("[V4+ Styles]", ass_text)
            self.assertIn("Dialogue: 0,", ass_text)
            if style in ("pulse", "neon"):
                self.assertIn("GILA", ass_text)
                self.assertIn("BANGET", ass_text)
            if style == "pulse":
                self.assertIn("&H0035E1FF&", ass_text)
                self.assertIn(r"\fscx114", ass_text)
            elif style == "neon":
                self.assertIn("&H0099D334&", ass_text)
                self.assertIn("Dialogue: 1,", ass_text)
            elif style == "box":
                self.assertIn("Style: CinemaBox,", ass_text)
            elif style == "editorial":
                self.assertIn("Style: Editorial,Georgia,", ass_text)


if __name__ == "__main__":
    unittest.main()
