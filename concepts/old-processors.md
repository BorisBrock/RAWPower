# Concept: No crash on old processors

> **Implemented** in January 2027. What differs from this concept: Windows does not need
> `DirectML.dll`, and the help needed small changes, as the library has a new name. The rest is the
> analysis from before.
>
> Tested on an emulated Intel Ivy Bridge: the app crashed there before, and starts now. Microsoft's
> library even ran a tiny network there, so the idea in section 7 looks possible.

| Question | Answer |
|---|---|
| What is wrong? | Without AVX2, the app crashes at startup, even if nobody uses AI. |
| What is the fix? | Load ONNX Runtime **when a network is first used**, and only if the processor can run it. |
| Does it cost speed? | **No.** On the graphics card, one tile takes 0.42 seconds, before and after. |
| Is it much work? | **Small.** A few lines in the app. Most of it is fetching and packing one other file. |

**My recommendation:** use the finished library that Microsoft publishes, instead of linking
ONNX Runtime into the app.

## 1. Why it crashes

ONNX Runtime is part of our executable today. Some of its code runs before `main()`, and the version
that the `ort` crate downloads is compiled for processors with AVX2 and BMI2. In a debugger, the
release build executes `mulx` (BMI2) before it reaches `main()`. An Intel Core of the third generation
does not know this instruction.

So `check_processor()` comes too late. It only helps once the app runs. I found this on Linux. Windows
was not tested, but probably has the same problem.

## 2. The fix

ONNX Runtime becomes a file next to the app. Nothing of it runs until the app loads it:

1. The user starts an AI feature.
2. `check_processor()` looks for AVX2, BMI2 and FMA. If one is missing, the known message appears.
3. Otherwise the app loads the library, and everything is as today.

If the file is missing or damaged, there is an error message instead of a crash.

### Where the library comes from

The npm package `onnxruntime-node` 1.31.1 (MIT) is made by Microsoft, and contains the library for
Windows and Linux, **with WebGPU**. Our `ort` crate expects version 1.31, so it fits. We need no npm,
only the archive.

| | Today | New |
|---|---|---|
| Linux | `libwebgpu_dawn.so` | `libonnxruntime.so.1` |
| Windows | `webgpu_dawn.dll`, `dxcompiler.dll` | `onnxruntime.dll`, `dxcompiler.dll`, maybe `DirectML.dll` |
| Download when building | By the `ort` crate | 115 MB, once, by our `build.rs` |

On Linux, the library has 48 MB, or 18 MB compressed. The app itself shrinks, as ONNX Runtime is no
longer inside.

### What I tried

A small test program ran our noise reduction network with both libraries, with the settings of the app,
on the laptop under Linux:

| One tile | Today | Microsoft's library |
|---|---|---|
| Graphics card | 0.42 s | 0.42 s |
| Processor | 2.1 to 3.0 s | 1.6 to 3.2 s |
| Loading the library | 0.03 s | 0.03 s |

The numbers checked in the results were the same. The times on the processor vary a lot between runs,
so they show no difference. A missing file gave an error, and no crash.

## 3. What changes

| File | Change |
|---|---|
| `Cargo.toml` | `ort` without default features, but with `load-dynamic`. `webgpu` stays, as it is needed for the settings. `sha2` also for `build.rs`. |
| `build.rs` | Fetches the archive once with `curl`, checks its SHA-256, unpacks the files with `tar` into the cache, and copies them next to the app. |
| `src/network.rs` | `ort::init_from(path)` instead of `ort::init()`, with the full path next to the app. |
| `src/network.rs` | `check_processor()` loses the condition `USING_PYKE_BINARIES`. **Important:** it would always be false now, and turn the check off. |
| `src/strips.rs` | Its test loads the library the same way. |
| `packaging/`, `ci.yml` | The new file names, and the new folder for the cache. |
| `docs/` | Nothing. "The rest of the app still works" becomes true. |

The full path matters: Windows can have its own, older `onnxruntime.dll`.

## 4. What I would not do

- **Run AI only on the processor,** as in pull request 7. It makes AI much slower for everybody.
- **Offer a second download for old processors.** Users would have to know which one they need.
- **Build ONNX Runtime ourselves.** It takes long, and we would have to maintain it.
- **Move AI into a second program.** It also works, but needs much more code.

## 5. Risks

- **Other networks:** I only tried the one for noise reduction. Masks, people and object removal have
  to run on the graphics card once, with the existing tests.
- **Windows:** not tried yet. The package has to start and remove noise on a real computer.
- **Updates:** a new version of `ort` may need a new version of the library. Both are fixed, so this
  cannot happen by accident.
- **Other systems:** the package has nothing for Macs with Intel processors, and no WebGPU for Linux on
  ARM. We publish no packages for either.

## 6. How we know that it works

1. The debugger finds no more instructions of this kind before `main()`.
2. The GPU tests for AI pass, and the release packages for Linux and Windows start.
3. **The real test:** the author of pull request 7 starts the Linux package on the Intel i7-3770, edits
   a photo, and gets the message when using AI.

## 7. Maybe later

Microsoft's library may choose its instructions while running, and so even work without AVX2. Then we
could drop the check, and old computers would get AI too, but slowly. Only a test on such a computer can
tell. It is not needed for this fix.
