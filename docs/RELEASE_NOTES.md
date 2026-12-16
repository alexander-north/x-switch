Faster monitor switching

- x-switch now checks and switches monitors in parallel. Each display can switch as soon as its own input check finishes.
- After detecting a USB change, x-switch waits 200 ms to switch back to this PC and 500 ms to switch away. Manual switching still starts immediately.
