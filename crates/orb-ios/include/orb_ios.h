// The C interface of crates/orb-ios (the iPad app's Rust side). See src/lib.rs for details.
//
// Threads: an OrbApp is used on the main thread only. The OrbAudio taken from it is used by
// the audio unit's render block only. Every pointer argument must be one this library returned
// and has not freed, or a buffer of the stated length.

#ifndef ORB_IOS_H
#define ORB_IOS_H

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

typedef struct OrbApp OrbApp;
typedef struct OrbAudio OrbAudio;

// A new player on the built-in drum kit with a new song holding the desktop app's four
// starter patterns, so Play is heard without a file. Free with orb_app_free.
OrbApp *orb_app_new(void);
void orb_app_free(OrbApp *app);

// Opens the song file at `path` (UTF-8) as the panel's File > Open does; an error shows in the
// panel's message box.
void orb_app_open_song(OrbApp *app, const char *path);

// The song's state: whether it has unsaved changes, whether it has a file. Its name (the
// file's name, or "Untitled") and its file's path (empty for none) are written to `buf` of
// `len` bytes, UTF-8, NUL-terminated and cut to fit; both return the full length in bytes.
bool orb_app_is_modified(const OrbApp *app);
bool orb_app_has_file(const OrbApp *app);
size_t orb_app_song_name(const OrbApp *app, char *buf, size_t len);
size_t orb_app_song_path(const OrbApp *app, char *buf, size_t len);

// Save: writes the song (ReBirth 2.x) to its file. False with nothing written when the song
// has no file, or when the write fails (the panel's message box says why, naming the file).
bool orb_app_save(OrbApp *app);
// Writes the song to `path` (UTF-8); the song then belongs to that file, with no unsaved
// changes. False when the write fails.
bool orb_app_save_to(OrbApp *app, const char *path);
// Replaces the song with the one orb_app_new starts with. Asks nothing: the app asks first.
void orb_app_new_song(OrbApp *app);
// Writes the song as Save would to `path` without changing it: it keeps its file and its
// unsaved changes (the recovery copy). False when the write fails.
bool orb_app_write_copy(OrbApp *app, const char *path);
// Opens the copy at `copy` as the song with unsaved changes whose file is `original` (NULL
// for none). False when the copy cannot be opened: the song stays as it was.
bool orb_app_restore(OrbApp *app, const char *copy, const char *original);

// Plays the mod file at `path` (UTF-8): its drum sounds replace the kit. A mod that is not
// recrypted, or a file that is no mod, shows a message in the panel and the kit stays.
void orb_app_open_mod(OrbApp *app, const char *path);

// Shows `message` (UTF-8) in the panel's message box.
void orb_app_report(OrbApp *app, const char *message);

// The folder where a song's mod is looked up by the name the song gives (UTF-8). Kept in
// memory only.
void orb_app_set_mods_dir(OrbApp *app, const char *path);

// Transport, as the panel's own buttons send it.
void orb_app_play(OrbApp *app);
void orb_app_stop(OrbApp *app);

// Call regularly on the main thread, also in the background: frees what the audio thread
// handed back. Returns whether the song plays.
bool orb_app_tick(OrbApp *app);

// What the audio thread reports, read on the main thread: render calls that went silent
// because the resampler failed, and render calls that took longer than the audio they produced.
uint64_t orb_app_output_errors(OrbApp *app);
uint64_t orb_app_overruns(const OrbApp *app);
// The frames the engine has rendered (44.1 kHz): it advances only while the output pulls.
uint64_t orb_app_frames(OrbApp *app);

// The audio half for a device at sample_rate Hz, once. NULL after the first call or for a rate
// the resampler refuses. Free with orb_audio_free once the audio unit has stopped.
OrbAudio *orb_app_take_audio(OrbApp *app, uint32_t sample_rate);

// The render block's body: fills `frames` floats of `left` and of `right`. No lock, no
// allocation.
void orb_audio_render(OrbAudio *audio, float *left, float *right, uint32_t frames);

void orb_audio_free(OrbAudio *audio);

// Touches on the panel's view (main thread): every UITouch's phase, its position in points
// from the view's top left, and an id that stays the same from its began to its ended or
// cancelled. They take effect in the next orb_view_frame.
enum {
    ORB_TOUCH_BEGAN = 0,
    ORB_TOUCH_MOVED = 1,
    ORB_TOUCH_ENDED = 2,
    ORB_TOUCH_CANCELLED = 3,
};
void orb_app_touch(OrbApp *app, uint64_t id, uint32_t phase, float x, float y);

// The panel's renderer on a CAMetalLayer the app owns (main thread only). Sizes are in pixels
// at `scale` pixels per point. orb_view_new returns NULL when the GPU setup fails.
typedef struct OrbView OrbView;
OrbView *orb_view_new(void *metal_layer, uint32_t width, uint32_t height, float scale);
void orb_view_resize(OrbView *view, uint32_t width, uint32_t height, float scale);
// Draws one frame of the app's panel at `now` seconds; false when none could be drawn.
bool orb_view_frame(OrbView *view, OrbApp *app, double now);
// Loads the panel's images again at the next frame: call it when the app becomes active again
// (GPU work sent while it was not active is dropped by iPadOS).
void orb_view_reload_images(OrbView *view);
uint64_t orb_view_frames(const OrbView *view);
void orb_view_free(OrbView *view);

#ifdef __cplusplus
}
#endif

#endif
