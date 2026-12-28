# Third-party notices

What `Nostos.exe`, `Nostos.Service.exe` and `nostos-watch.exe` contain that somebody else wrote.
Tools that only take part in the build are not listed. The crates are linked into the programs;
`cargo tree -e normal -p nostos-app --target x86_64-pc-windows-msvc` shows where each one comes
in. Every crate that offers a choice of licences is used under the MIT licence.

## Rust crates

| Crate | Version | Licence | Copyright |
| --- | --- | --- | --- |
| [windows](https://github.com/microsoft/windows-rs), windows-core | 0.62.2 | MIT or Apache-2.0 | Copyright (c) Microsoft Corporation. |
| windows-collections, windows-future | 0.3.2 | MIT or Apache-2.0 | Copyright (c) Microsoft Corporation. |
| windows-link, windows-threading | 0.2.1 | MIT or Apache-2.0 | Copyright (c) Microsoft Corporation. |
| windows-numerics | 0.3.1 | MIT or Apache-2.0 | Copyright (c) Microsoft Corporation. |
| windows-result | 0.4.1 | MIT or Apache-2.0 | Copyright (c) Microsoft Corporation. |
| windows-strings | 0.5.1 | MIT or Apache-2.0 | Copyright (c) Microsoft Corporation. |
| [serde](https://github.com/serde-rs/serde), serde_core | 1.0.230 | MIT or Apache-2.0 | Erick Tryzelaar, David Tolnay |
| [serde_json](https://github.com/serde-rs/json) | 1.0.157 | MIT or Apache-2.0 | the serde_json authors |
| [itoa](https://github.com/dtolnay/itoa) | 1.0.19 | MIT or Apache-2.0 | David Tolnay |
| [zmij](https://github.com/dtolnay/zmij) | 1.0.23 | MIT | David Tolnay |
| [memchr](https://github.com/BurntSushi/memchr) | 2.8.4 | Unlicense or MIT | Copyright (c) 2015 Andrew Gallant |

The licence files of serde, serde_core, serde_json, itoa and zmij carry no copyright line, so the
table names their authors.

## The Rust standard library

MIT or Apache-2.0, copyright The Rust Project Developers (see https://thanks.rust-lang.org).
It includes hashbrown (Copyright (c) 2016 Amanieu d'Antras), rustc-demangle and backtrace
(Copyright (c) 2014 Alex Crichton), each MIT or Apache-2.0, and compiler-builtins (Copyright
2003-2019 University of Illinois at Urbana-Champaign), Apache-2.0 with the LLVM exception. Its
character tables come from Unicode, under the [Unicode licence](#unicode-license-v3) below.

## NVIDIA NVAPI SDK

`crates/games/src/nvidia/driver-settings.json` is generated from `NvApiDriverSettings.h` in the
[NVIDIA NVAPI SDK](https://github.com/NVIDIA/nvapi), by `scripts/gen-nvidia-labels.py`. The
structure layouts and function ids in `crates/games/src/nvidia/nv_api.rs` follow `nvapi.h` from
the same SDK. MIT.

```
SPDX-FileCopyrightText: Copyright (c) 2019-2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
SPDX-License-Identifier: MIT
```

## The MIT licence

This text applies to everything above that is under the MIT licence, together with the copyright
lines given there.

```
Permission is hereby granted, free of charge, to any person obtaining a
copy of this software and associated documentation files (the "Software"),
to deal in the Software without restriction, including without limitation
the rights to use, copy, modify, merge, publish, distribute, sublicense,
and/or sell copies of the Software, and to permit persons to whom the
Software is furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in
all copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT.  IN NO EVENT SHALL
THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING
FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER
DEALINGS IN THE SOFTWARE.
```

## UNICODE LICENSE V3

```
COPYRIGHT AND PERMISSION NOTICE

Copyright © 1991-2024 Unicode, Inc.

NOTICE TO USER: Carefully read the following legal agreement. BY
DOWNLOADING, INSTALLING, COPYING OR OTHERWISE USING DATA FILES, AND/OR
SOFTWARE, YOU UNEQUIVOCALLY ACCEPT, AND AGREE TO BE BOUND BY, ALL OF THE
TERMS AND CONDITIONS OF THIS AGREEMENT. IF YOU DO NOT AGREE, DO NOT
DOWNLOAD, INSTALL, COPY, DISTRIBUTE OR USE THE DATA FILES OR SOFTWARE.

Permission is hereby granted, free of charge, to any person obtaining a
copy of data files and any associated documentation (the "Data Files") or
software and any associated documentation (the "Software") to deal in the
Data Files or Software without restriction, including without limitation
the rights to use, copy, modify, merge, publish, distribute, and/or sell
copies of the Data Files or Software, and to permit persons to whom the
Data Files or Software are furnished to do so, provided that either (a)
this copyright and permission notice appear with all copies of the Data
Files or Software, or (b) this copyright and permission notice appear in
associated Documentation.

THE DATA FILES AND SOFTWARE ARE PROVIDED "AS IS", WITHOUT WARRANTY OF ANY
KIND, EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF
MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT OF
THIRD PARTY RIGHTS.

IN NO EVENT SHALL THE COPYRIGHT HOLDER OR HOLDERS INCLUDED IN THIS NOTICE
BE LIABLE FOR ANY CLAIM, OR ANY SPECIAL INDIRECT OR CONSEQUENTIAL DAMAGES,
OR ANY DAMAGES WHATSOEVER RESULTING FROM LOSS OF USE, DATA OR PROFITS,
WHETHER IN AN ACTION OF CONTRACT, NEGLIGENCE OR OTHER TORTIOUS ACTION,
ARISING OUT OF OR IN CONNECTION WITH THE USE OR PERFORMANCE OF THE DATA
FILES OR SOFTWARE.

Except as contained in this notice, the name of a copyright holder shall
not be used in advertising or otherwise to promote the sale, use or other
dealings in these Data Files or Software without prior written
authorization of the copyright holder.
```
