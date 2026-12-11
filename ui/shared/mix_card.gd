class_name MixCard extends SongItemV

const PAIRS := [
	[Color("ff8a9a"), Color("ff4f7b")],
	[Color("ffb36b"), Color("ff6a3d")],
	[Color("ffe36e"), Color("ffa62b")],
	[Color("8ef0a8"), Color("2fc77a")],
	[Color("7fe3ff"), Color("2f9bff")],
	[Color("b9a3ff"), Color("7b5cff")],
	[Color("ff9ee8"), Color("d14bff")],
	[Color("7ff5df"), Color("1fc6c0")],
	[Color("ffc3a0"), Color("ff6f91")],
	[Color("c2f970"), Color("44d07b")],
	[Color("a0c4ff"), Color("bdb2ff")],
	[Color("fdd6bd"), Color("f79d65")],
	[Color("ff6b6b"), Color("feca57")],
	[Color("48dbfb"), Color("ff9ff3")],
]
const ASPECT := 440.0 / 620.0
const ROUND := 999
const LAYOUTS := [
	[[0.055, 0.04, 0.66, ROUND, 0.0], [0.57, 0.34, 0.39, ROUND, 0.0], [0.27, 0.53, 0.3, ROUND, 0.0]],
	[[0.1, 0.06, 0.6, 48, -8.0], [0.42, 0.22, 0.48, 40, 10.0], [0.08, 0.44, 0.36, 32, -4.0]],
	[[0.2, 0.05, 0.6, ROUND, 0.0], [0.05, 0.42, 0.27, ROUND, 0.0], [0.68, 0.4, 0.27, ROUND, 0.0]],
	[[0.06, 0.06, 0.52, 28, -12.0], [0.4, 0.1, 0.52, 28, 9.0], [0.24, 0.38, 0.4, 28, -2.0]],
	[[0.06, 0.05, 0.62, ROUND, 0.0], [0.55, 0.3, 0.4, 40, 12.0], [0.2, 0.5, 0.28, ROUND, 0.0]],
	[[0.08, 0.06, 0.42, 36, 0.0], [0.5, 0.06, 0.42, ROUND, 0.0], [0.29, 0.36, 0.42, 36, 0.0]],
]
const DECOR_ALPHA := 0.18
const RINGS := 4

@onready var circles: Array[Cover] = [%Cover, %Second, %Third]
@onready var fill: TextureRect = %Fill
@onready var decor: Control = %Decor

var _style := 0

func _ready() -> void:
	super()
	decor.draw.connect(_draw_decor)
	decor.resized.connect(decor.queue_redraw)

func show_mix(mix: Dictionary) -> void:
	if not is_node_ready():
		await ready
	var id := str(mix.get("id", ""))
	var mix_name := str(mix.get("name", ""))
	setup(mix_name, _eyebrow(id.trim_prefix(MediaPlayer.MIX_PREFIX), mix_name))
	_style = get_index()
	_paint(PAIRS[_style % PAIRS.size()])
	_arrange(LAYOUTS[_style % LAYOUTS.size()])
	decor.queue_redraw()
	var covers := {}
	for track: Dictionary in (await MediaPlayer.get_playlist(id)).get("tracks", []):
		var cover := MediaPlayer.cover_of(track)
		covers[cover[1]] = cover
		if covers.size() == circles.size():
			break
	if not is_inside_tree():
		return
	var found := covers.values()
	for index in circles.size():
		circles[index].visible = index < found.size()
		if circles[index].visible:
			circles[index].show_cover(found[index][0], found[index][1])

func _paint(pair: Array) -> void:
	use_custom_colors = true
	custom_bg_color = pair[0]
	custom_gradient_color = pair[1]
	var gradient := Gradient.new()
	gradient.colors = PackedColorArray(pair)
	var paint := GradientTexture2D.new()
	paint.gradient = gradient
	match _style % 3:
		0:
			paint.fill_to = Vector2.ONE
		1:
			paint.fill_to = Vector2.DOWN
		2:
			paint.fill = GradientTexture2D.FILL_RADIAL
			paint.fill_from = Vector2(0.2, 0.15)
			paint.fill_to = Vector2(1.1, 1.1)
	fill.texture = paint

func _arrange(layout: Array) -> void:
	for index in circles.size():
		var spot: Array = layout[index]
		var shape := circles[index]
		shape.anchor_left = spot[0]
		shape.anchor_top = spot[1]
		shape.anchor_right = spot[0] + spot[2]
		shape.anchor_bottom = spot[1] + spot[2] * ASPECT
		shape.offset_left = 0.0
		shape.offset_top = 0.0
		shape.offset_right = 0.0
		shape.offset_bottom = 0.0
		shape.corner_radius = spot[3]
		shape.offset_transform_enabled = spot[4] != 0.0
		shape.offset_transform_pivot_ratio = Vector2.ONE * 0.5
		shape.offset_transform_rotation = deg_to_rad(spot[4])

func _draw_decor() -> void:
	var ink := Color(1, 1, 1, DECOR_ALPHA)
	var area := decor.size
	match _style % 4:
		0:
			for ring in RINGS:
				decor.draw_arc(Vector2(area.x, 0.0), area.x * (0.35 + ring * 0.22), 0.0, TAU, 96, ink, area.x * 0.025, true)
		1:
			decor.draw_circle(Vector2(area.x * 0.85, area.y * 0.75), area.x * 0.55, ink)
		2:
			for stripe in RINGS + 2:
				var start := Vector2(area.x * (stripe * 0.3 - 0.4), area.y)
				decor.draw_line(start, start + Vector2(area.y, -area.y), ink, area.x * 0.06, true)

static func _eyebrow(id: String, mix_name: String) -> String:
	if id.begins_with("artist:"):
		return "Featuring " + mix_name.trim_suffix(" Mix")
	if id.begins_with("genre:"):
		return "Your genres"
	if id.begins_with("decade:"):
		return "Throwback"
	match id:
		"discovery":
			return "Nari's recommendations"
		"repeat":
			return "Your top songs"
		"favorites":
			return "From your likes"
	return "Made for you"
