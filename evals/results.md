# Evaluation: every case

<!-- Written by `shipm eval readme` from results.json. Do not edit. -->

**Of 5 changes that keep what a function does, shipm judged 2 the same, found both versions failing alike in 1 and raised 0 false alarms.**

From [eval run 49236636989](https://github.com/trestoncuzzort/shipm/actions/runs/49236636989) at commit [`51d7500`](https://github.com/trestoncuzzort/shipm/commit/51d750030c8821a602e7430cd8e6bab1666a1f5f), 8 cases in 1 job, with a time cap of 600 seconds per function. Each case was checked once. "Same" holds within the bounds: loops unwound up to 17 times, 8 elements behind each pointer parameter, 8 answers per outside function. Tools: shipm 0.1.0, CBMC 6.11.0, `gcc (Ubuntu 13.3.0-6ubuntu2~24.04.1) 13.3.0`.

| Set | Right answer | Cases | Not run | Right | Old crash shown | False alarms | Missed: `unknown` | Missed: no difference reported | Missed: other |
|---|---|---|---|---|---|---|---|---|---|
| `fixes-dev` | a difference | 3 | 0 | 2 | - | - | 1 | 0 | 0 |
| `refactors` | no difference | 5 | 0 | 3 | - | 0 | 2 | - | 0 |

Reasons for `unknown`, over all sets: `time cap` 2, `unsupported type` 1.

### fixes-dev

| Case | Function | Expected | shipm | Right | Seconds |
|---|---|---|---|---|---|
| [json-c](https://github.com/json-c/json-c/pull/992) | `json_patch_apply_test` | changed | unknown: `unsupported type: parameter res: struct json_object **` | no | 0 |
| [libuv](https://github.com/libuv/libuv/pull/5414) | `uv__utf8_decode1_slow` | changed | changed: the return value and where p stops differ for `pe = buffer start + 2`, `a = 247`: the old version returns `32061`, the new one `4294967295`. | yes | 1 |
| [msgpack-c](https://github.com/msgpack/msgpack-c/pull/1209) | `msgpack_object_print_buffer` | changed | changed: the return value and the buffer behind buffer differ for `buffer_size = 6`, `o = 0x08000000000000000000000001000400e9fffd23806b640a`: the old version returns `0`, the new one `2`. | yes | 60 |

### refactors

| Case | Function | Expected | shipm | Right | Seconds |
|---|---|---|---|---|---|
| [c-ares-dns-flags-arevalid](https://github.com/c-ares/c-ares/pull/583) | `ares_dns_flags_arevalid` | same | same | yes | 1 |
| [c-ares-log2](https://github.com/c-ares/c-ares/pull/583) | `ares__log2` | same | unknown: `time cap` | no | 601 |
| [libuv-inet-pton6](https://github.com/libuv/libuv/pull/4789) | `inet_pton6` | same | both_misbehave: both versions fail `AddressSanitizer: stack-buffer-overflow in memcpy (sanitizer_common_interceptors_memintrinsics.inc:115)`; not a difference, and it matters only if a caller can pass this input. | yes | 65 |
| [zlib-ng-adler32-combine](https://github.com/zlib-ng/zlib-ng/pull/2149) | `adler32_combine_` | same | unknown: `time cap` | no | 600 |
| [zlib-ng-crc32-braid](https://github.com/zlib-ng/zlib-ng/pull/2072) | `crc32_braid` | same | same | yes | 212 |
