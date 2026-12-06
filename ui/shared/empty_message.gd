@tool
class_name EmptyMessage extends VBoxContainer


@export var icon: Texture2D:
	set(value):
		icon = value
		_apply()
@export var title: String = "":
	set(value):
		title = value
		_apply()
@export_multiline var subtitle: String = "":
	set(value):
		subtitle = value
		_apply()

@onready var glyph: TextureRect = %Glyph

func _ready() -> void:
	_apply()
	if Engine.is_editor_hint():
		return
	var rest := glyph.offset_top
	var reach := glyph.offset_bottom
	var bob := func(offset: float):
		glyph.offset_top = rest + offset
		glyph.offset_bottom = reach + offset
	UI.bob(glyph, bob)

func show_message(message: Array) -> void:
	icon = message[0]
	title = message[1]
	subtitle = message[2]

func _apply() -> void:
	if not is_node_ready():
		return
	glyph.texture = icon
	%Title.text = title
	%Subtitle.text = subtitle
	%Subtitle.visible = not subtitle.is_empty()
