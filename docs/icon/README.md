# The library's icon

`songmachine-lib.svg` is the drawing; `songmachine-lib-256.png` is it rendered at 256 pixels, for
places that take no SVG. The SVG is the source: change it, then render the PNG again.

Three crate layers are stacked, one per application that shares them, each in that application's
lead hue: TickTapDrum's coral at the bottom, KaraokeMachine's magenta in the middle and
PianoMachine's amber on top, with a pair of beamed eighth notes printed on the top layer. The ground
is PianoMachine's navy.

Nothing compiles or ships it: the repository's `README.md` is its only reader.
