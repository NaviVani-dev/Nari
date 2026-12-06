class_name WebScreen extends Page

const OPTIONS := ["url", "incognito", "desktop_mode", "user_agent", "transparent", "devtools", "autoplay", "zoom", "screen"]
const PARKED := Vector2(-30000, 0)

var transient := true
var kept: Control

@onready var view: Control = %View
@onready var message: EmptyMessage = get_node_or_null("%Message")

func _ready() -> void:
	kept = data.get("view") as Control
	set_process(kept != null)
	if kept:
		view.hide()
	for key in OPTIONS:
		if data.has(key):
			view.set(key, data[key])
	view.set("scripts", PackedStringArray(data.get("scripts", [])))
	if message:
		message.subtitle = message.subtitle % str(data.get("service", ""))
	Main.page_changed.connect(_on_page_changed)

func _on_page_changed(_page: Main.Pages, _data: Dictionary) -> void:
	if Main.get_page() != self:
		view.hide()

func _process(_delta: float) -> void:
	if not is_instance_valid(kept):
		return
	var here := Main.get_page() == self
	kept.global_position = view.global_position if here else PARKED
	kept.size = view.size

func _exit_tree() -> void:
	if is_instance_valid(kept):
		kept.global_position = PARKED
