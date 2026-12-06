@tool
class_name SongItemV extends NariButton

@onready var cover: Cover = %Cover
@onready var title: NariLabel = %Title
@onready var subtitle: NariLabel = %Subtitle
@onready var subtitle_row: TitleRow = %SubtitleRow
@onready var live_chip: LiveChip = %LiveChip
@onready var actions: Control = get_node_or_null("%Actions")

const COVER_ACTION := preload("res://ui/shared/CoverAction.tscn")
const PLAY_ICON := preload("res://assets/icons/play.svg")
const MORE_ICON := preload("res://assets/icons/more.svg")
const LIGHT_TINT := 0.5
const CONTRAST_DARK := 0.75
const CONTRAST_LIGHT := 0.55
const GLOW_LIFT := 0.25

var _title: String = ""
var _subtitle: String = ""
var _cover_kind: String = ""
var _cover_id: String = ""
var _like: Array = []
var _live: = false
var _pointed := false
var _play_action: HintButton
var _options_action: HintButton
var artist_id := "":
	set(value):
		artist_id = value
		if subtitle:
			subtitle.mouse_filter = Control.MOUSE_FILTER_IGNORE if artist_id.is_empty() else Control.MOUSE_FILTER_STOP
var on_play := Callable():
	set(value):
		on_play = value
		_show_actions()

func setup(item_title: String, item_subtitle: String, cover_kind: String = "", cover_id: String = "", like: Array = [], live: bool = false) -> void:
	_like = like
	_live = live
	_title = item_title
	_subtitle = item_subtitle
	_cover_kind = cover_kind
	_cover_id = cover_id
	if is_node_ready():
		_apply()

func _ready() -> void:
	super()
	if Engine.is_editor_hint():
		return
	marquee_on_focus([title, subtitle])
	UI.link(subtitle, func(): Main.change_page(Main.Pages.Artist, {"artist_id": artist_id}))
	artist_id = artist_id
	if actions:
		mouse_entered.connect(_point.bind(true))
		mouse_exited.connect(_point.bind(false))
		focus_entered.connect(_show_actions)
		focus_exited.connect(_show_actions)
		InputGlyphs.mode_changed.connect(_show_actions.unbind(1))
	_apply()

func _apply() -> void:
	title.text = _title
	subtitle.text = _subtitle
	title.skeleton = _cover_kind == "loading" and _title.is_empty()
	subtitle.skeleton = title.skeleton
	live_chip.visible = _live
	subtitle_row.visible = not _subtitle.is_empty() or title.skeleton or _live
	if _cover_kind == "loading":
		cover.show_loading()
	elif _cover_id.is_empty():
		cover.clear()
	else:
		cover.show_cover(_cover_kind, _cover_id)
	cover.like = _like


func _point(inside: bool) -> void:
	_pointed = inside
	_show_actions()

func _show_actions() -> void:
	if not actions or not is_node_ready():
		return
	actions.visible = on_play.is_valid() and (has_focus() and InputGlyphs.navigating() or _pointed)
	if not actions.visible:
		return
	if not _play_action:
		_play_action = COVER_ACTION.instantiate()
		_options_action = COVER_ACTION.instantiate()
		actions.add_child(_play_action)
		actions.move_child(_play_action, 0)
		actions.add_child(_options_action)
	_tint_actions()
	_play_action.hint = {"icon": PLAY_ICON, "glyph": InputGlyphs.Glyph.X, "action": on_play}
	_options_action.hint = {"icon": MORE_ICON, "glyph": InputGlyphs.Glyph.Y, "action": context_requested.emit}
	_options_action.visible = not context_requested.get_connections().is_empty()

func _tint_actions() -> void:
	var tint := CoverPalette.dominant(cover.texture, ThemeEngine.get_color(ThemeEngine.Colors.AccentBg))
	tint = tint.darkened(CONTRAST_DARK) if tint.get_luminance() > LIGHT_TINT else tint.lightened(CONTRAST_LIGHT)
	var ink := Color.BLACK if tint.get_luminance() > LIGHT_TINT else Color.WHITE
	for button: NariButton in [_play_action, _options_action]:
		button.use_custom_colors = true
		button.custom_bg_color = tint
		button.custom_gradient_color = tint.lightened(GLOW_LIFT)
		button.custom_fg_color = ink

func trigger_glyph(event: InputEvent) -> bool:
	if on_play.is_valid() and event.is_action_pressed(InputGlyphs.action_of(InputGlyphs.Glyph.X)):
		on_play.call()
		return true
	if not context_requested.get_connections().is_empty() and event.is_action_pressed(InputGlyphs.action_of(InputGlyphs.Glyph.Y)):
		context_requested.emit()
		return true
	return false
