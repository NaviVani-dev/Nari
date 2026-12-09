extends Node

signal changed

const ROOT := "user://widevine"
const STATE := ROOT + "/state.json"
const DOWNLOAD := ROOT + "/download.crx"
const UNPACK := ROOT + "/download.zip"
const UPDATE := "https://update.googleapis.com/service/update2/json"
const COMPONENT := "oimompecagnajdejgnnjijobebaeigek"
const KEEP := 3
const DAY := 86400
const SIZE_HINT := "~21 MB"
const UNAVAILABLE := "Widevine is not available on this device"
const SECTION := "widevine"
const CHECK_DAYS := 31
const MAX_AGE_DAYS := 90

var _http := HTTPService.new()
var _l := Log.new("Widevine", Color("e0b060"))
var _state := {}
var _active := ""
var _declined := false
var _busy := false
var _latest := {}
var _checking := false

signal _free

func _ready() -> void:
	add_child(_http)
	DirAccess.make_dir_recursive_absolute(ROOT)
	_state = JsonUtil.parse_dict(FileAccess.get_file_as_string(STATE)) if FileAccess.file_exists(STATE) else {}

func supported() -> bool:
	return WidevineModule.supported()

func from_system() -> bool:
	return WidevineModule.from_system()

func check_days() -> int:
	return int(SettingsManager.get_value(SECTION, "check_days", CHECK_DAYS))

func max_age_days() -> int:
	return int(SettingsManager.get_value(SECTION, "max_age_days", MAX_AGE_DAYS))

func current() -> String:
	return str(_state.get("current", ""))

func versions() -> Array:
	var list: Array = _state.get("versions", {}).keys()
	list.sort_custom(func(a: String, b: String): return AppUpdates.is_newer(a, b))
	return list

func installed_at(version: String) -> int:
	return int(_state.get("versions", {}).get(version, 0))

func last_check() -> int:
	return int(_state.get("checked", 0))

func ensure(plugin: Object, done: Callable) -> void:
	var problem := await ready_for(_plugin_name(plugin))
	if done.is_valid():
		done.call(problem.is_empty(), problem)

func ready_for(who: String) -> String:
	if not supported():
		return UNAVAILABLE
	if from_system():
		return WidevineModule.activate("")
	while _busy:
		await _free
	if not _active.is_empty():
		_check_later()
		return ""
	_busy = true
	var problem := await _prepare(who)
	_busy = false
	_free.emit()
	if problem.is_empty():
		_check_later()
	else:
		WidevineModule.refuse(problem)
	return problem

func _prepare(who: String) -> String:
	if _module_path().is_empty():
		if _declined:
			return "Widevine isn't installed"
		var problem := await _offer(who)
		if not problem.is_empty():
			return problem
	elif await _too_old():
		var answer := await _ask("Widevine needs an update", "The Widevine module on this device is too old. Update it to keep playing protected music.", "Update", "Not now")
		if not answer:
			return "Widevine needs an update"
		var problem := await install_latest(false)
		if not problem.is_empty():
			return problem
	return _activate()

func _offer(who: String) -> String:
	var body := "%s needs Google's Widevine module to play protected music. It is downloaded from Google (%s)." % [who, SIZE_HINT]
	if await _ask("Install Widevine?", body, "Install", "Cancel"):
		return await install_latest(true)
	_declined = true
	return "Widevine isn't installed"

func _too_old() -> bool:
	var version := current()
	if version.is_empty():
		return false
	if Time.get_unix_time_from_system() - installed_at(version) < max_age_days() * DAY:
		return false
	var latest := await latest()
	return not latest.is_empty() and AppUpdates.is_newer(str(latest.version), version)

func _activate() -> String:
	var path := _module_path()
	var problem := WidevineModule.activate(path)
	if problem.is_empty():
		_active = path
		return ""
	_l.warn("Widevine %s didn't load: %s" % [current(), problem])
	var previous := versions().filter(func(version: String): return version != current())
	if not previous.is_empty():
		var broken := current()
		use_version(previous[0])
		if WidevineModule.activate(_module_path()).is_empty():
			_active = _module_path()
			Dialog.confirm("Widevine %s didn't work, Nari went back to %s" % [broken, current()], "OK", Callable())
			return ""
	return "Widevine didn't load: " + problem

func _check_later() -> void:
	if _checking or check_days() <= 0 or from_system():
		return
	if Time.get_unix_time_from_system() - last_check() < check_days() * DAY:
		return
	_checking = true
	var latest := await latest()
	_state["checked"] = int(Time.get_unix_time_from_system())
	_save()
	if not latest.is_empty() and AppUpdates.is_newer(str(latest.version), current()):
		if await _ask("Widevine update", "Widevine %s is available, you have %s. Update now?" % [latest.version, current()], "Update", "Not now"):
			var problem := await install_latest(false)
			if not problem.is_empty():
				Dialog.confirm(problem, "OK", Callable())
	_checking = false

func latest() -> Dictionary:
	if not _latest.is_empty():
		return _latest
	var platform: Dictionary = WidevineModule.platform()
	if platform.is_empty():
		return {}
	var body := {"request": {
		"@os": platform.os, "@updater": "chrome", "acceptformat": "crx3", "protocol": "3.1",
		"prodversion": "140.0.0.0", "updaterversion": "140.0.0.0", "arch": platform.arch, "nacl_arch": platform.arch,
		"os": {"platform": platform.platform, "arch": platform.arch, "version": "10.0"},
		"app": [{"appid": COMPONENT, "version": "0.0.0.0", "updatecheck": {}}],
	}}
	var response := await _http.request(UPDATE, PackedStringArray(["Content-Type: application/json"]), HTTPClient.METHOD_POST, JSON.stringify(body))
	if response == null or not response.succeeded():
		_l.warn("Google's update service can't be reached")
		return {}
	var answer := JsonUtil.parse_dict(response.body_as_string().trim_prefix(")]}'").strip_edges())
	var check: Dictionary = answer.get("response", {}).get("app", [{}])[0].get("updatecheck", {})
	var manifest: Dictionary = check.get("manifest", {})
	var packages: Array = manifest.get("packages", {}).get("package", [])
	if manifest.get("version", "") == "" or packages.is_empty():
		_l.warn("Google offers no Widevine module for this device (%s)" % check.get("status", "?"))
		return {}
	var urls: Array = []
	for url: Dictionary in check.get("urls", {}).get("url", []):
		var base := str(url.get("codebase", ""))
		if base.begins_with("https://"):
			urls.append(base + str(packages[0].get("name", "")))
	_latest = {"version": str(manifest.version), "urls": urls, "hash": str(packages[0].get("hash_sha256", "")).to_lower()}
	return _latest

func install_latest(ask_license: bool) -> String:
	_latest = {}
	var latest := await latest()
	if latest.is_empty():
		return "Google's update service can't be reached"
	while Main.input_view() == null:
		await get_tree().process_frame
	var progress := Dialog.busy("Downloading Widevine", "Version %s" % latest.version)
	var bar := ProgressSlider.new()
	bar.show_grabber = false
	bar.editable = false
	bar.focus_mode = Control.FOCUS_NONE
	bar.mouse_filter = Control.MOUSE_FILTER_IGNORE
	bar.max_value = 1.0
	bar.step = 0.0
	bar.custom_minimum_size.y = 42
	progress.content.add_child(bar)
	progress.popup()
	var request: Array = []
	var watch := func():
		while is_instance_valid(bar):
			if not request.is_empty() and is_instance_valid(request.back()):
				var total := float(request.back().get_body_size())
				if total > 0.0:
					bar.value = request.back().get_downloaded_bytes() / total
			await get_tree().create_timer(0.1).timeout
	watch.call()
	var got := false
	for url: String in latest.urls:
		if await _http.download(url, DOWNLOAD, PackedStringArray(), func(http: HTTPRequest): request.append(http)) and FileAccess.get_sha256(DOWNLOAD) == latest.hash:
			got = true
			break
	bar.value = 1.0
	progress.close()
	if not got:
		DirAccess.remove_absolute(DOWNLOAD)
		return "Widevine couldn't be downloaded"
	var files := _unpack()
	DirAccess.remove_absolute(DOWNLOAD)
	DirAccess.remove_absolute(UNPACK)
	if files.is_empty():
		return "The Widevine package couldn't be read"
	if ask_license or not _state.get("accepted", false):
		var license: String = files.license.get_string_from_utf8()
		if not await _ask("Google's Widevine terms", license, "Accept", "Cancel"):
			_declined = true
			return "Widevine isn't installed"
	var folder := ROOT.path_join(latest.version)
	DirAccess.make_dir_recursive_absolute(folder)
	var target := folder.path_join(WidevineModule.platform().file)
	var file := FileAccess.open(target + ".part", FileAccess.WRITE)
	if file == null:
		return "Widevine couldn't be saved"
	file.store_buffer(files.library)
	file.close()
	DirAccess.rename_absolute(target + ".part", target)
	_state["accepted"] = true
	var known: Dictionary = _state.get("versions", {})
	known[latest.version] = int(Time.get_unix_time_from_system())
	_state["versions"] = known
	_state["checked"] = int(Time.get_unix_time_from_system())
	use_version(latest.version)
	_prune()
	_l.log("Widevine %s installed" % latest.version)
	return _activate() if not _active.is_empty() else ""

func _unpack() -> Dictionary:
	var crx := FileAccess.get_file_as_bytes(DOWNLOAD)
	if crx.size() < 12 or crx.slice(0, 4).get_string_from_ascii() != "Cr24":
		return {}
	var start := 12 + crx.decode_u32(8)
	var zip := FileAccess.open(UNPACK, FileAccess.WRITE)
	zip.store_buffer(crx.slice(start))
	zip.close()
	var reader := ZIPReader.new()
	if reader.open(UNPACK) != OK:
		return {}
	var platform: Dictionary = WidevineModule.platform()
	var library := reader.read_file("_platform_specific/%s/%s" % [platform.folder, platform.file])
	var license := reader.read_file("LICENSE")
	reader.close()
	if library.is_empty():
		return {}
	return {"library": library, "license": license}

func use_version(version: String) -> void:
	_state["current"] = version
	_save()
	if not _active.is_empty():
		_active = ""
		_activate()
	changed.emit()

func remove() -> void:
	for version in versions():
		_delete_version(version)
	_state = {}
	_save()
	_active = ""
	_declined = false
	changed.emit()

func _prune() -> void:
	var kept := 0
	for version in versions():
		kept += 1
		if kept > KEEP and version != current():
			_delete_version(version)

func _delete_version(version: String) -> void:
	var folder := ROOT.path_join(version)
	for name in DirAccess.get_files_at(folder):
		DirAccess.remove_absolute(folder.path_join(name))
	DirAccess.remove_absolute(folder)
	var known: Dictionary = _state.get("versions", {})
	known.erase(version)
	_state["versions"] = known
	_save()

func _module_path() -> String:
	if current().is_empty():
		return ""
	var path := ProjectSettings.globalize_path(ROOT.path_join(current()).path_join(WidevineModule.platform().get("file", "")))
	return path if FileAccess.file_exists(path) else ""

func _plugin_name(plugin: Object) -> String:
	if plugin and "manifest" in plugin:
		return str(plugin.manifest.get("name", plugin.id))
	return "A plugin"

func _ask(title: String, body: String, accept: String, decline: String) -> bool:
	return await _choose(title, body, [accept, decline]) == 0

func _choose(title: String, body: String, choices: Array) -> int:
	while Main.input_view() == null:
		await get_tree().process_frame
	var dialog := Dialog.menu(title)
	dialog.dismissable = false
	var text := NariLabel.new()
	text.text = body
	text.font_size = 30 if Main.desktop else 38
	text.autowrap_mode = TextServer.AUTOWRAP_WORD_SMART
	dialog.content.add_child(text)
	var picked := [-1]
	for index in choices.size():
		var style := Dialog.Style.PRIMARY if index == 0 else Dialog.Style.NORMAL
		dialog.add_button(choices[index], func(): picked[0] = index, style)
	dialog.popup()
	await dialog.finished
	return picked[0]

func _save() -> void:
	var file := FileAccess.open(STATE, FileAccess.WRITE)
	if file:
		file.store_string(JSON.stringify(_state, "\t"))

func summary() -> String:
	if not supported():
		return UNAVAILABLE
	if from_system():
		return "Provided by Android"
	return "Version %s" % current() if not current().is_empty() else "Not installed"

func settings_entries(refresh: Callable) -> Array:
	var icon: Texture2D = preload("res://assets/icons/privacy.svg")
	var status := {"title": "Widevine", "description": "Lets plugins play protected music", "icon": icon, "value": summary, "section": "Status"}
	if not supported() or from_system():
		return [status]
	var date := func(stamp: int) -> String: return Time.get_date_string_from_unix_time(stamp) if stamp > 0 else "Never"
	var entries: Array = [status]
	if not current().is_empty():
		entries.append({"title": "Installed", "description": "When this version was installed", "icon": preload("res://assets/icons/date.svg"), "value": func(): return date.call(installed_at(current())), "section": "Status"})
	var after := func(problem: String):
		if not problem.is_empty():
			Dialog.confirm(problem, "OK", Callable())
		refresh.call()
	entries.append_array([
		{"title": "Update now", "description": "Downloads the newest Widevine from Google", "icon": preload("res://assets/icons/download.svg"), "section": "Updates",
			"value": func(): return "Last check: " + date.call(last_check()),
			"action": func(): after.call(await install_latest(false))},
		_days("Check for updates every", "How often Nari looks for a newer Widevine", preload("res://assets/icons/time.svg"), "check_days", CHECK_DAYS, [7, 14, 31, 0], refresh),
		_days("Require an update after", "How old Widevine can get before plugins can't use it until it's updated", preload("res://assets/icons/recent.svg"), "max_age_days", MAX_AGE_DAYS, [60, 90, 180], refresh),
	])
	for version in versions():
		entries.append({"title": "Widevine " + version, "description": "Installed " + date.call(installed_at(version)), "icon": icon, "section": "Versions",
			"value": func(): return "In use" if version == current() else "Use this",
			"action": func():
				use_version(version)
				refresh.call()})
	if _module_path().is_empty():
		entries.append({"title": "Install Widevine", "description": "Downloads Widevine from Google (%s)" % SIZE_HINT, "icon": preload("res://assets/icons/download.svg"), "section": "Versions",
			"action": func():
				_declined = false
				after.call(await install_latest(true))})
	else:
		entries.append({"title": "Remove Widevine", "description": "Deletes every version Nari downloaded", "icon": preload("res://assets/icons/delete.svg"), "section": "Versions",
			"action": func(): Dialog.confirm("Remove Widevine?", "Remove", func():
				remove()
				refresh.call(), true)})
	return entries

func _days(title: String, description: String, icon: Texture2D, key: String, fallback: int, options: Array, refresh: Callable) -> Dictionary:
	var name := func(days: int) -> String: return "Never" if days <= 0 else "%d days" % days
	return {"title": title, "description": description, "icon": icon, "section": "Updates",
		"value": func(): return name.call(int(SettingsManager.get_value(SECTION, key, fallback))),
		"choices": {
			"options": options.map(func(days: int): return {"value": days, "label": name.call(days)}),
			"get": func(): return int(SettingsManager.get_value(SECTION, key, fallback)),
			"set": func(days: Variant):
				SettingsManager.set_value(SECTION, key, int(days))
				refresh.call(),
		},
		"reset": func(): SettingsManager.set_value(SECTION, key, fallback)}
