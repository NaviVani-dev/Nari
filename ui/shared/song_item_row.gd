@tool
class_name SongItemRow extends SongItemCompact

@onready var artist: NariLabel = %Artist
@onready var album: NariLabel = %Album
@onready var duration: NariLabel = %Duration
@onready var stripe: Control = %Stripe

func _ready() -> void:
	super()
	item_rect_changed.connect(_stripe)

func _stripe() -> void:
	var step := size.y + float(get_parent().get("separation"))
	stripe.visible = roundi(position.y / maxf(step, 1.0)) % 2 == 1

func _apply() -> void:
	super()
	artist.text = str(item.get("artist", ""))
	album.text = str(item.get("album", ""))
	album.visible = not album.text.is_empty()
	duration.text = MediaPlayer.format_duration(int(item.get("duration", 0))) if item.get("duration", 0) else ""
	for label: NariLabel in [artist, album, duration]:
		label.skeleton = item.get("skeleton", false)

func _refresh_like() -> void:
	super()
	liked.modulate.a = 1.0 if liked.visible else 0.0
	liked.visible = true
