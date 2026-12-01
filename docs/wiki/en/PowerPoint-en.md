🌐 [[Deutsch|PowerPoint]] · **English**

# PowerPoint

The official PowerPoint plugin controls an already open presentation on the
**Host**: start/end the show, move to the next/previous slide, go to slide N,
show a black/white screen and switch arrow/pen. Keys can display the slide
number, total and a host-local timer.

## Setup

1. Install the official plugin `.wsd` from the [[plugin gallery|Plugins-en]].
2. Review and approve `app-bridge:powerpoint` and the limited plugin storage.
3. Open Microsoft PowerPoint and the presentation under the **same user
   context as Wireless Stream Deck**.
4. Bind the plugin actions to keys in the editor.

Wireless Stream Deck never starts PowerPoint itself and does not keep an
invisible copy running. `start` requires an active presentation.

## Platforms

### Windows

The app binds through COM to an existing `PowerPoint.Application` instance.
PowerPoint and Wireless Stream Deck must run in the same user and privilege
context. If PowerPoint is busy, the bridge retries only briefly and then
returns a clear error.

Laser control uses PowerPoint's separate `LaserPointerEnabled` property. Older
Office versions that do not expose it return “unsupported”; the app never
falls back to risky keyboard input.

### macOS

The first PowerPoint call asks for Automation permission. If it was denied or
revoked, enable Wireless Stream Deck's control of Microsoft PowerPoint under
**System Settings → Privacy & Security → Automation**.

A running show's direct `go to` command is not available in the PowerPoint
dictionary. The plugin therefore uses a bounded next/previous loop to reach
the requested slide. With no running show, `goto` returns an error rather than
changing the presentation. Laser control is not scriptable on macOS; arrow and
pen are supported.

## Timer and errors

The timer is plugin/host state, not an Office timer value. It is held in the
limited plugin storage and rendered by live `status()`.

Linux does not support this bridge. Public errors stay concise: PowerPoint not
running, no active presentation, no running show, slide out of range, PowerPoint
busy or unsupported on the current platform.
