# Acknowledgments

This project bundles third-party source code from the following projects.
Each component is governed by its own license, reproduced below
verbatim in addition to existing alongside its source under
`upb-sys/vendor/`.

The `upb-sys` and `upb` crates themselves are governed by
[`LICENSE`](./LICENSE) (Apache-2.0, Copyright 2026 Signeen Inc.). See
also [`NOTICE`](./NOTICE) for Apache-2.0-required attribution.

---

## upb

- **Source:** https://github.com/protocolbuffers/protobuf (subpath `upb/`)
- **Vendored version:** see `upb-sys/vendor/VERSION` (currently
  `v3.28.3`, SHA `5fda5abda3dee5f7a102c85860594bff8d8610bd`)
- **In-tree location:** `upb-sys/vendor/upb/`
- **License:** BSD-3-Clause
- **License file in tree:** `upb-sys/vendor/upb/LICENSE`

```
Copyright 2008 Google Inc.  All rights reserved.

Redistribution and use in source and binary forms, with or without
modification, are permitted provided that the following conditions are
met:

    * Redistributions of source code must retain the above copyright
notice, this list of conditions and the following disclaimer.
    * Redistributions in binary form must reproduce the above
copyright notice, this list of conditions and the following disclaimer
in the documentation and/or other materials provided with the
distribution.
    * Neither the name of Google Inc. nor the names of its
contributors may be used to endorse or promote products derived from
this software without specific prior written permission.

THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS
"AS IS" AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT
LIMITED TO, THE IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR
A PARTICULAR PURPOSE ARE DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT
OWNER OR CONTRIBUTORS BE LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL,
SPECIAL, EXEMPLARY, OR CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT
LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR SERVICES; LOSS OF USE,
DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND ON ANY
THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT
(INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE
OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.
```

---

## utf8_range

- **Source:** https://github.com/protocolbuffers/protobuf (subpath
  `third_party/utf8_range/`)
- **In-tree location:** `upb-sys/vendor/utf8_range/`
- **License:** MIT
- **License file in tree:** `upb-sys/vendor/utf8_range/LICENSE`

```
MIT License

Copyright (c) 2019 Yibo Cai
Copyright 2022 Google LLC

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```

---

## How to update this file

When `upb-sys/scripts/update-vendor.sh` bumps the vendored upb release,
re-run the license-sync step:

```bash
# Refresh vendor/upb/LICENSE with whatever upstream ships at the new tag:
cp upb-sys/vendor-fresh/protobuf/upb/LICENSE upb-sys/vendor/upb/LICENSE
# (utf8_range's LICENSE is preserved by `cp -R third_party/utf8_range`.)
```

`update-vendor.sh` does this automatically and verifies both vendored
LICENSE files still match what's reproduced above. If upstream changes
their copyright notice the script will exit with a diff for review.
