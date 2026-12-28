import unittest

from PIL import Image

from tools.check_monitor_edge import bottom_rim


class MonitorEdgeTest(unittest.TestCase):
    def setUp(self):
        self.image = Image.new("RGB", (542, 606), (70, 80, 55))
        self.rect = (209, 227, 518, 457)

    def test_reported_one_pixel_full_width_bottom_line_is_detected(self):
        for x in range(209, 518):
            self.image.putpixel((x, 456), (245, 245, 245))
        result = bottom_rim(self.image, self.rect)
        self.assertTrue(result["isolated_light_bottom_rim"])
        self.assertEqual(result["rows"], [{"y": 456, "fraction": 1.0}])

    def test_clean_blurred_surface_or_light_background_is_not_a_one_pixel_rim(self):
        self.assertFalse(bottom_rim(self.image, self.rect)["isolated_light_bottom_rim"])
        self.image.paste((245, 245, 245), (0, 455, 542, 606))
        self.assertFalse(bottom_rim(self.image, self.rect)["isolated_light_bottom_rim"])

    def test_small_light_details_do_not_count_as_full_width_border(self):
        for x in range(240, 260):
            self.image.putpixel((x, 456), (245, 245, 245))
        self.assertFalse(bottom_rim(self.image, self.rect)["isolated_light_bottom_rim"])


if __name__ == "__main__":
    unittest.main()
