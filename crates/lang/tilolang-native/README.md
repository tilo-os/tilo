# tilolang-native

A [tilolang](https://code.tilo.so/tilo/tilo) package's native part: a program of the package's
own, for the work its tilolang and wasm leave to native code, drawing its own surface on the GPU.

A package names the part's crate in its `app` header:

```
app com.example.shapes "Shapes" (icon: .circle, native: "native")
```

`tilolang build` compiles the crate for each target Tilo runs native parts on (Linux) and
carries the program in the package. A device runs it the first time one of the package's windows
opens there and the person allowed it: as a process of its own, in the package's sandbox, with
the GPU. It ends with the package's last window there, or when the person takes the answer back
in Settings › Permissions.

The part holds no state. It follows the package's records over the link the device gives it,
draws from them, and changes them only by running the package's own actions, so every change has
history, undo and permissions like any other.

`tilolang new NAME --native` makes such a package.
