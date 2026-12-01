class_name DesktopHero extends ItemInfo

const STACK_BELOW := 2040.0
const HERO_COVER_MIN := 500.0
const HERO_COVER_MAX := 875.0
const COVER_SLACK := 375.0
const TITLE_SIZE := 98
const TITLE_MIN := 65

@onready var artist_chip: Control = %ArtistChip
@onready var avatar: Cover = %Avatar
@onready var artist_name: NariLabel = %ArtistName
@onready var chips: Array = meta.get_children()

var _artist_id := ""
var collapsed := false:
	set(value):
		if collapsed == value:
			return
		collapsed = value
		_fit()

func _ready() -> void:
	super()
	artist_chip.gui_input.connect(_on_artist_input)

func _get_minimum_size() -> Vector2:
	return Vector2(0.0, row.get_combined_minimum_size().y) if is_node_ready() else Vector2.ZERO

func show_skeleton() -> void:
	super()
	artist_chip.visible = false
	for chip: Control in chips:
		chip.visible = false

func show_info(info: Dictionary) -> void:
	super(info)
	_artist_id = str(info.get("artist_id", ""))
	artist_chip.visible = not _artist_id.is_empty()
	if artist_chip.visible:
		subtitle.visible = false
		avatar.show_cover(MediaPlayer.COVER_ARTIST, _artist_id)
		artist_name.text = str(info.get("subtitle", ["", ""])[1])
	var entries: Array = info.get("meta", [])
	for index in chips.size():
		chips[index].visible = index < entries.size()
		if chips[index].visible:
			chips[index].get_node("Line").set_line(entries[index][0], str(entries[index][1]))
	_fit()

func _fit() -> void:
	var stacked := size.x < STACK_BELOW
	var side := clampf(size.x * 0.5 - COVER_SLACK, HERO_COVER_MIN, HERO_COVER_MAX)
	var room := size.x if stacked else size.x - side - row.get_theme_constant("separation")
	var width := title.get_theme_font("font").get_string_size(title.text, HORIZONTAL_ALIGNMENT_LEFT, -1, TITLE_SIZE).x
	row.vertical = stacked
	cover.visible = not collapsed
	meta.visible = not collapsed
	cover.custom_minimum_size = Vector2.ONE * side
	cover.size_flags_horizontal = Control.SIZE_SHRINK_CENTER if stacked else Control.SIZE_SHRINK_BEGIN
	title.font_size = clampi(int(TITLE_SIZE * room / maxf(width, 1.0)), TITLE_MIN, TITLE_SIZE)
	title.horizontal_alignment = HORIZONTAL_ALIGNMENT_CENTER if stacked else HORIZONTAL_ALIGNMENT_LEFT
	meta.alignment = FlowContainer.ALIGNMENT_CENTER if stacked else FlowContainer.ALIGNMENT_BEGIN
	actions.alignment = BoxContainer.ALIGNMENT_CENTER if stacked else BoxContainer.ALIGNMENT_BEGIN
	for line: Control in [artist_chip, subtitle]:
		line.size_flags_horizontal = Control.SIZE_SHRINK_CENTER if stacked else Control.SIZE_SHRINK_BEGIN

func _on_artist_input(event: InputEvent) -> void:
	if event is InputEventMouseButton and event.pressed and event.button_index == MOUSE_BUTTON_LEFT:
		Main.change_page(Main.Pages.Artist, {"artist_id": _artist_id})
