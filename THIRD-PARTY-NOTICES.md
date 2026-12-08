# Third-party notices

COMplete is MIT-licensed (see [LICENSE](LICENSE)). It also contains the
following third-party material, under its own licence.

## MAME: SM8500 decimal adjust

The `DA` (decimal adjust) logic in `emulator/crates/gc-core/src/cpu/exec.rs`
(`da8`) follows MAME's SM8500 CPU core. Elsewhere MAME is used only as a
behavioural reference: the emulator is compared against it, but no other code
is taken from it.

```
license:BSD-3-Clause
copyright-holders:Wilbert Pol

Redistribution and use in source and binary forms, with or without
modification, are permitted provided that the following conditions are met:

1. Redistributions of source code must retain the above copyright notice, this
   list of conditions and the following disclaimer.

2. Redistributions in binary form must reproduce the above copyright notice,
   this list of conditions and the following disclaimer in the documentation
   and/or other materials provided with the distribution.

3. Neither the name of the copyright holder nor the names of its contributors
   may be used to endorse or promote products derived from this software
   without specific prior written permission.

THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS IS"
AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE
IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE ARE
DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT HOLDER OR CONTRIBUTORS BE LIABLE
FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL
DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR
SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER
CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY,
OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE
OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.
```

## Fonts and icons in the desktop app

Bundled unmodified, with their licences in
`emulator/crates/gc-desktop/assets/licences/`:

- Inter (SIL Open Font License 1.1)
- JetBrains Mono (SIL Open Font License 1.1)
- Phosphor Icons (MIT)

## Demo BIOS and cart

`emulator/demo/` holds an open BIOS and a demo cartridge built by the COMplete
homebrew studio (MIT, same author). They contain no Tiger code or data. See
`emulator/demo/README.md`.
