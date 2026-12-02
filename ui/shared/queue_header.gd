class_name QueueHeader extends MarginContainer

@onready var title: NariLabel = %Title
@onready var note: NariLabel = %Note
@onready var chip: NariButton = %Chip
@onready var art: Cover = %Art

func show_header(entry: Dictionary) -> void:
	if not is_node_ready():
		await ready
	title.text = str(entry["header"])
	note.text = str(entry.get("note", ""))
	note.visible = not note.text.is_empty()
	art.visible = entry.has("art")
	if art.visible:
		art.show_cover(entry["art"][0], entry["art"][1])
	chip.visible = entry.has("on_chip")
	chip.text = str(entry.get("chip", ""))
	chip.icon = entry.get("chip_icon")
	chip.flip_v = entry.get("flip", false)
	for connection in chip.pressed.get_connections():
		chip.pressed.disconnect(connection.callable)
	if chip.visible:
		chip.pressed.connect(entry["on_chip"])
