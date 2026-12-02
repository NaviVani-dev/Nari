class_name CoverPalette

const SAMPLE_SIZE: = 64
const TINT_SIZE := 8
const HUES := 12

static var _tints := {}

static func sample(image: Image) -> PackedByteArray:
	var copy: = image.duplicate() as Image
	if copy.is_compressed():
		copy.decompress()
	copy.convert(Image.FORMAT_RGBA8)
	copy.resize(SAMPLE_SIZE, SAMPLE_SIZE, Image.INTERPOLATE_BILINEAR)
	return copy.get_data()

static func build_theme(base: ThemeResource, pixels: PackedByteArray, dark: bool) -> ThemeResource:
	if pixels.is_empty() or not Native.has_class("NariPalette"):
		return base
	var colors: Dictionary = Native.call_static("NariPalette", "from_pixels", [pixels, dark])
	if colors.is_empty():
		return base
	var theme: ThemeResource = base.duplicate()
	theme.paints = base.paints.duplicate()
	for field: String in colors:
		theme.set(field, colors[field])
		theme.paints.erase(field)
	return theme

static func dominant(texture: Texture2D, fallback: Color) -> Color:
	if texture == null:
		return fallback
	var key := texture.get_instance_id()
	if not _tints.has(key):
		_tints[key] = _dominant_of(texture.get_image(), fallback)
	return _tints[key]

static func _dominant_of(image: Image, fallback: Color) -> Color:
	if image == null or image.is_empty():
		return fallback
	var copy := image.duplicate() as Image
	if copy.is_compressed():
		copy.decompress()
	copy.convert(Image.FORMAT_RGBA8)
	copy.resize(TINT_SIZE, TINT_SIZE, Image.INTERPOLATE_BILINEAR)
	var weights := PackedFloat32Array()
	weights.resize(HUES)
	var sums: Array[Color] = []
	sums.resize(HUES)
	sums.fill(Color(0, 0, 0, 0))
	for y in TINT_SIZE:
		for x in TINT_SIZE:
			var color := copy.get_pixel(x, y)
			var bucket := mini(int(color.h * HUES), HUES - 1)
			var weight := color.s * color.v + 0.02
			weights[bucket] += weight
			sums[bucket] += color * weight
	var best := 0
	for bucket in HUES:
		if weights[bucket] > weights[best]:
			best = bucket
	return Color(sums[best] / weights[best], 1.0) if weights[best] > 0.0 else fallback
