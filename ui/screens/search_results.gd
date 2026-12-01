extends Page

const SECTION := preload("res://ui/shared/DiscoverSection.tscn")
const SEARCH_ICON := preload("res://assets/icons/search.svg")
const IDLE := [SEARCH_ICON, "Search your favorite songs", "Find any song, album or artist in your music"]
const NOTHING := [SEARCH_ICON, "No results", "Try other words or check the spelling"]
const TOP_RESULTS := 12

@onready var sections: VBoxContainer = %Sections
@onready var empty: EmptyMessage = %Empty

func _ready() -> void:
	var query := str(data.get("query", "")).strip_edges()
	empty.show_message(IDLE if query.is_empty() else NOTHING)
	if query.is_empty():
		return
	empty.visible = false
	var found: Dictionary = await MediaPlayer.search(query)
	if not is_inside_tree():
		return
	var tracks: Array = found.get("tracks", [])
	var specs: Array = [
		{"title": "Top Results", "kind": "quick_picks", "items": tracks.slice(0, TOP_RESULTS)},
		{"title": "Artists", "kind": "artists", "items": found.get("artists", [])},
		{"title": "Albums", "kind": "albums", "items": found.get("albums", [])},
		{"title": "Playlists", "kind": "playlists", "items": found.get("playlists", [])},
		{"title": "Songs", "kind": "quick_picks", "items": tracks.slice(TOP_RESULTS)},
	]
	for spec: Dictionary in specs:
		if spec.items.is_empty():
			continue
		var section: DiscoverSection = SECTION.instantiate()
		sections.add_child(section)
		section.show_section(spec, spec.items)
	empty.visible = sections.get_child_count() == 0

func focus_content() -> void:
	for section: DiscoverSection in sections.get_children():
		var first := section.first_item()
		if first:
			first.grab_focus()
			return
