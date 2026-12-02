class_name RevealSlot extends Control

@export var duration := 0.3

@onready var content: Control = get_child(0)

var shown := true
var reveal := 1.0:
	set(value):
		reveal = value
		update_minimum_size()
var _tween: Tween

func _ready() -> void:
	shown = visible
	reveal = float(shown)
	content.minimum_size_changed.connect(update_minimum_size)

func _get_minimum_size() -> Vector2:
	return Vector2(content.get_combined_minimum_size().x * reveal, 0.0) if is_node_ready() else Vector2.ZERO

func set_shown(value: bool) -> void:
	shown = value
	show()
	clip_contents = true
	if _tween:
		_tween.kill()
	var time := 0.0 if Main.reduce_motion else duration
	_tween = create_tween().set_parallel(true).set_trans(Tween.TRANS_CUBIC).set_ease(Tween.EASE_OUT)
	_tween.tween_property(self, "reveal", float(shown), time)
	_tween.tween_property(self, "modulate:a", float(shown), time)
	_tween.chain().tween_callback(_settle)

func _settle() -> void:
	clip_contents = false
	visible = shown
