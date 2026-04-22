typedef void (*HotkeyCallback)(int hotkey_id, void *context);

void *install_event_handler(HotkeyCallback callback, void *context);
int uninstall_event_handler(void *event_handler_ref);
void *register_hotkey(int hotkey_id, int modifiers, int key_code);
int unregister_hotkey(void *hotkey_ref);
