# Shapes

A tilolang package that carries a native part of its own: a program, in `native/`, that draws
the shape on the GPU in a window of its own.

The package's state is tilolang's: the `Shape` record and its `change_colour` action, with
history, undo and permissions. The native part holds nothing: it follows the record over the link
the device gives it and draws from it, and a press on its surface runs `change_colour`, as the
button in the package's window does.

- `tilolang build` compiles the part for this machine and carries it in the package.
- The first time the package's window opens on a device, the person is asked whether it may run
  its own program there. Settings › Permissions lists the answer and takes it back, which ends the
  part; the rest of the app keeps working without it.
