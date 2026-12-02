extends CarrouselPage

const UP_ICON := preload("res://assets/icons/chevron_left.svg")

var _tracks: Array = []

func _ready() -> void:
	super()
	var folder: Dictionary = await MediaPlayer.provider.get_folder(str(data.get("folder_id", "")))
	_tracks = folder.get("tracks", [])
	var up: Array = [{"parent": data["parent"]}] if data.has("parent") else []
	fill(up + folder.get("folders", []) + _tracks)

func _item_of(entry: Dictionary) -> Dictionary:
	if entry.has("parent"):
		return {
			"title": "Parent folder",
			"subtitle": "",
			"cover_kind": MediaPlayer.COVER_PLAYLIST,
			"cover_id": "",
			"pressed": Main.change_page.bind(Main.Pages.Folders, entry["parent"]),
			"menu": Callable(),
			"icon": UP_ICON,
		}
	if entry.has("title"):
		var item := _track_item(entry, MediaPlayer.Context.ALL)
		item["pressed"] = func(): MediaPlayer.play_tracks(_tracks, str(entry.get("id", "")))
		item["icon"] = TRACK_ICON
		return item
	var folder_id := str(entry.get("id", ""))
	return {
		"title": str(entry.get("name", "")),
		"subtitle": "",
		"cover_kind": MediaPlayer.COVER_PLAYLIST,
		"cover_id": folder_id,
		"pressed": func(): Main.change_page(Main.Pages.Folders, {"folder_id": folder_id, "parent": data.duplicate()}),
		"menu": Callable(),
		"icon": ITEM_ICONS["folders"],
	}

func _subtitle() -> String:
	return str(data.get("folder_id", "")).replace("\\", "/").trim_prefix("/").replace("/", "  ›  ")

func _page_actions() -> Array:
	return []
