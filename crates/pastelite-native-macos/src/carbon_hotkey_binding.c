#include "carbon_hotkey_binding.h"

#include <Carbon/Carbon.h>

static HotkeyCallback g_hotkey_callback = NULL;
static void *g_hotkey_context = NULL;

static OSStatus handle_hotkey_event(
    EventHandlerCallRef next_handler, EventRef event, void *user_data)
{
    (void)next_handler;
    (void)user_data;

    if (g_hotkey_callback == NULL || g_hotkey_context == NULL)
    {
        return noErr;
    }

    EventHotKeyID hotkey_id;
    OSStatus status = GetEventParameter(
        event,
        kEventParamDirectObject,
        typeEventHotKeyID,
        NULL,
        sizeof(hotkey_id),
        NULL,
        &hotkey_id);

    if (status == noErr)
    {
        g_hotkey_callback((int)hotkey_id.id, g_hotkey_context);
    }

    return noErr;
}

void *install_event_handler(HotkeyCallback callback, void *context)
{
    if (callback == NULL || context == NULL)
    {
        return NULL;
    }

    g_hotkey_callback = callback;
    g_hotkey_context = context;

    EventTypeSpec event_type;
    event_type.eventClass = kEventClassKeyboard;
    event_type.eventKind = kEventHotKeyPressed;

    EventHandlerRef handler = NULL;
    OSStatus status = InstallEventHandler(
        GetApplicationEventTarget(),
        handle_hotkey_event,
        1,
        &event_type,
        context,
        &handler);

    return status == noErr ? handler : NULL;
}

int uninstall_event_handler(void *handler_ref)
{
    if (handler_ref == NULL)
    {
        return eventNotHandledErr;
    }

    g_hotkey_callback = NULL;
    g_hotkey_context = NULL;
    return (int)RemoveEventHandler((EventHandlerRef)handler_ref);
}

void *register_hotkey(int hotkey_id, int modifiers, int key_code)
{
    EventHotKeyRef hotkey_ref = NULL;
    EventHotKeyID event_hotkey_id;
    event_hotkey_id.signature = 'ptlt';
    event_hotkey_id.id = (UInt32)hotkey_id;

    OSStatus status = RegisterEventHotKey(
        (UInt32)key_code,
        (UInt32)modifiers,
        event_hotkey_id,
        GetApplicationEventTarget(),
        0,
        &hotkey_ref);

    return status == noErr ? hotkey_ref : NULL;
}

int unregister_hotkey(void *hotkey_ref)
{
    if (hotkey_ref == NULL)
    {
        return eventNotHandledErr;
    }

    return (int)UnregisterEventHotKey((EventHotKeyRef)hotkey_ref);
}
