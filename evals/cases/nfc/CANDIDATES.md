# `nfc`: every commit looked at

The rule is in [`README.md`](README.md). Searched on 2026-12-21, commits up to 2026-12-20.
85 commits matched the search. 47 were looked at before the set was full: 20 kept, 27 not candidates.
None was left out for want of a compile database, and the reserve was not reached. The rest were not read.

A case names a `pull_request` when the commit came through one (GitHub links it to the commit, its message closes it, or it is the merge that brought the commit in) and the `commit` otherwise.

## Clones

| Repository | Head searched | Matches | Looked at | Kept |
|---|---|---|---|---|
| `c-ares/c-ares` | `d462f628fbe2` | 8 | 7 | 3 |
| `curl/curl` | `9fd1c2a1a646` | 16 | 4 | 3 |
| `libarchive/libarchive` | `2d3a85391019` | 25 | 7 | 3 |
| `libevent/libevent` | `d7e23b675629` | 1 | 1 | 0 |
| `libexpat/libexpat` | `8d86e27ed1ae` | 4 | 4 | 1 |
| `libgit2/libgit2` | `7d179f79d6ae` | 9 | 7 | 3 |
| `pnggroup/libpng` | `cd08bc1a156b` | 0 | 0 | 0 |
| `libssh2/libssh2` | `42e3e67ecf64` | 2 | 2 | 0 |
| `libuv/libuv` | `40cb258b5cdb` | 12 | 7 | 3 |
| `nghttp2/nghttp2` | `9abd276f53fe` | 0 | 0 | 0 |
| `zlib-ng/zlib-ng` | `4b2303866148` | 2 | 2 | 1 |
| `facebook/zstd` | `6b69fd7c7df1` | 6 | 6 | 3 |

## Round 1

| Project | Commit | Date | Result |
|---|---|---|---|
| c-ares | [`6a4206f`](https://github.com/c-ares/c-ares/commit/6a4206f50a0c95af86fb87ec5779459bfcf9d1ec) | 2026-12-13 | **kept** (1): [`ares_addr4_word`](c-ares-6a4206f.toml) in `src/lib/ares_update_servers.c` |
| curl | [`65262be`](https://github.com/curl/curl/commit/65262be0ab08b7c696ed127adf207b1b0e6d006d) | 2026-02-23 | **kept** (2): [`on_resp_header`](curl-65262be.toml) in `lib/cf-h1-proxy.c` |
| libarchive | [`8997a98`](https://github.com/libarchive/libarchive/commit/8997a98e560378f508be6492dfd2805589180497) | 2026-08-20 | not a candidate: the only changes in `.c` files are the names in function definitions; no function of the same name has a changed body |
| libarchive | [`9c5210e`](https://github.com/libarchive/libarchive/commit/9c5210e8a566d76c05aee7c7190606b2ba51e53c) | 2026-07-04 | **kept** (3): [`archive_write_pax_header`](libarchive-9c5210e.toml) in `libarchive/archive_write_set_format_pax.c` |
| libevent | [`799053d`](https://github.com/libevent/libevent/commit/799053db8a2fc0b185769a1cb7b41b46634ed1de) | 2019-04-10 | not a candidate: the claim is argued "from the server perspective" for one function's input, and the message has `Fixes:` lines naming a bug |
| libexpat | [`8a80bd5`](https://github.com/libexpat/libexpat/commit/8a80bd5bb8b10e4f95d4102e29b20ffb9e3d9705) | 2026-08-20 | **kept** (4): [`storeAtts`](libexpat-8a80bd5.toml) in `expat/lib/xmlparse.c` |
| libgit2 | [`761b09a`](https://github.com/libgit2/libgit2/commit/761b09ac3eab8a1cdf836d412ce9419ce3226be4) | 2026-12-14 | **kept** (5): [`check_prefix`](libgit2-761b09a.toml) in `src/libgit2/patch_parse.c` |
| libssh2 | [`fc7e79e`](https://github.com/libssh2/libssh2/commit/fc7e79e44274d259ba6fad511ea1b4213b8b6b35) | 2023-05-01 | not a candidate: "No change in behavior otherwise" covers only what the fix does not touch |
| libssh2 | [`d4a768a`](https://github.com/libssh2/libssh2/commit/d4a768af4ed3180f9596b32c4b162a3db9d4366e) | 2010-03-03 | not a candidate: the message says return codes are changed to more detailed ones |
| libuv | [`c511d1c`](https://github.com/libuv/libuv/commit/c511d1ca929344300b1fb58b1b428cd412f4b70c) | 2026-12-18 | not a candidate: only comments change |
| libuv | [`ce0631e`](https://github.com/libuv/libuv/commit/ce0631e53017c39b3355986231af844d78802e4a) | 2026-12-16 | **kept** (6): [`uv__stream_eof`](libuv-ce0631e.toml) in `src/unix/stream.c` |
| zlib-ng | [`554dde0`](https://github.com/zlib-ng/zlib-ng/commit/554dde03042cfadc7502aa0f8a11fbd9a4756702) | 2026-05-01 | not a candidate: no `.c` file changes (the code is in `inffast_tpl.h`) |
| zlib-ng | [`a209cd5`](https://github.com/zlib-ng/zlib-ng/commit/a209cd5da4055d730f3546dc7fdff0f75ce418e6) | 2026-04-16 | **kept** (7): [`deflate_slow`](zlib-ng-a209cd5.toml) in `deflate_slow.c` |
| zstd | [`7c1d37c`](https://github.com/facebook/zstd/commit/7c1d37c3b83572234b783ead5011586397e28dc2) | 2026-12-08 | not a candidate: a fix; "No functional change" is said of one file in one of its parts |
| zstd | [`06e948c`](https://github.com/facebook/zstd/commit/06e948c6899877d299d4271fd79ec210cd60951d) | 2026-11-15 | not a candidate: a fix; "no behavior change is expected" is said of some APIs only |
| zstd | [`1fcad56`](https://github.com/facebook/zstd/commit/1fcad56180820e2ada36bc3d05def7352c9c2562) | 2026-08-27 | not a candidate: only comments change, in headers |
| zstd | [`8193250`](https://github.com/facebook/zstd/commit/8193250615f56ace446a3bf963d195f9f33fa9a9) | 2023-11-21 | **kept** (8): [`ZSTD_clampCParams`](zstd-8193250.toml) in `lib/compress/zstd_compress.c` |

## Round 2

| Project | Commit | Date | Result |
|---|---|---|---|
| c-ares | [`643a4e1`](https://github.com/c-ares/c-ares/commit/643a4e13190e1c804858246dbc7d26c9d351058c) | 2026-10-18 | **kept** (9): [`ares_library_init`](c-ares-643a4e1.toml) in `src/lib/ares_library_init.c` |
| curl | [`d7a9f1a`](https://github.com/curl/curl/commit/d7a9f1ab15e48a08fe2e927caabefaa09600d445) | 2026-02-05 | **kept** (10): [`Curl_connect`](curl-d7a9f1a.toml) in `lib/url.c` |
| libarchive | [`426f2ae`](https://github.com/libarchive/libarchive/commit/426f2aef8635708ceee9f7d501ebc37535294f86) | 2026-07-04 | **kept** (11): [`header_common`](libarchive-426f2ae.toml) in `libarchive/archive_read_support_format_tar.c` |
| libexpat | [`a40d23d`](https://github.com/libexpat/libexpat/commit/a40d23df087462045b9e217caa3a4690bf86b745) | 2017-07-22 | not a candidate: changes a test file only |
| libexpat | [`6b2ead8`](https://github.com/libexpat/libexpat/commit/6b2ead89fb90548c964960760058d36b0122b4a4) | 2017-07-22 | not a candidate: changes a test file only |
| libexpat | [`69c6603`](https://github.com/libexpat/libexpat/commit/69c66034fee3fda77baf52d92bfc4870a1196ea8) | 2017-02-14 | not a candidate: changes a test file only |
| libgit2 | [`41da4e1`](https://github.com/libgit2/libgit2/commit/41da4e16eb01a7bb19c52bbc4251963be192ba69) | 2020-12-10 | **kept** (12): [`maybe_modified_submodule`](libgit2-41da4e1.toml) in `src/diff_generate.c` |
| libuv | [`f6b7133`](https://github.com/libuv/libuv/commit/f6b713398e464a9f166328765be1703fd860981f) | 2026-06-09 | not a candidate: a fix; "non-functional change" is said of one of its items |
| libuv | [`dc117c7`](https://github.com/libuv/libuv/commit/dc117c7decf7a1e7c128e42993318edbd150373b) | 2025-07-07 | not a candidate: a function moves from a header into a `.c` file; no function there before and after has a changed body |
| libuv | [`7b4cf04`](https://github.com/libuv/libuv/commit/7b4cf04a914116d998c5ebcbf2d53b6848b2f65e) | 2024-12-13 | **kept** (13): [`uv__udp_send`](libuv-7b4cf04.toml) in `src/unix/udp.c` |
| zstd | [`dd4de1d`](https://github.com/facebook/zstd/commit/dd4de1dd7a78ccff933025cf1de08a75d310802b) | 2023-11-20 | **kept** (14): [`HUF_DecompressFastArgs_init`](zstd-dd4de1d.toml) in `lib/decompress/huf_decompress.c` |

## Round 3

| Project | Commit | Date | Result |
|---|---|---|---|
| c-ares | [`e281649`](https://github.com/c-ares/c-ares/commit/e2816497e30240408cf486df0b4afb52a2dd31cb) | 2026-10-18 | not a candidate: "No behaviour change for host names that fit the buffer" is limited to some inputs |
| c-ares | [`fa19c1d`](https://github.com/c-ares/c-ares/commit/fa19c1d1caaea3b119cb781cd5653881cc1c399a) | 2026-10-18 | not a candidate: documentation only |
| c-ares | [`380be0d`](https://github.com/c-ares/c-ares/commit/380be0d3c5b56156712025782d26a084147804b3) | 2026-07-08 | not a candidate: a new feature; the match is "NFC normalization" (Unicode) |
| c-ares | [`a0d832c`](https://github.com/c-ares/c-ares/commit/a0d832c9d7809e8f56d49ec146ecf106d37f09bb) | 2026-07-05 | not a candidate: "No functional changes except" returning an error on overflow |
| c-ares | [`162debf`](https://github.com/c-ares/c-ares/commit/162debf3cc5aca7e552552b2b353191315807acd) | 2018-07-28 | **kept** (15): [`ares_dup`](c-ares-162debf.toml) in `ares_init.c` |
| curl | [`b226bd6`](https://github.com/curl/curl/commit/b226bd679a68b8bf94cbb6d58837f00251560e63) | 2023-09-25 | not a candidate: no `.c` file changes |
| curl | [`bc642cb`](https://github.com/curl/curl/commit/bc642cb333052347a1ddf8247ff4f8e2132bf7c6) | 2023-07-22 | **kept** (16): [`curl_ws_send`](curl-bc642cb.toml) in `lib/ws.c` |
| libarchive | [`1e81181`](https://github.com/libarchive/libarchive/commit/1e811811752f49f9fa8303a2f81b391f566ece57) | 2026-06-11 | not a candidate: white space only |
| libarchive | [`6a714b6`](https://github.com/libarchive/libarchive/commit/6a714b66f0376a8cee3fca4a013abb7c70f6e6a1) | 2026-06-11 | not a candidate: comments only (and tests) |
| libarchive | [`1430b20`](https://github.com/libarchive/libarchive/commit/1430b203fe07d9d589c58174aa6762c65a7d1f02) | 2026-06-01 | not a candidate: white space only |
| libarchive | [`922c97d`](https://github.com/libarchive/libarchive/commit/922c97d681461703fc76133eb7ca7e7a9c920ab2) | 2026-05-25 | **kept** (17): [`lz4_reader_bid`](libarchive-922c97d.toml) in `libarchive/archive_read_support_filter_lz4.c` |
| libgit2 | [`2375be4`](https://github.com/libgit2/libgit2/commit/2375be48309e25178fad67ed4f811b948f748478) | 2019-06-24 | not a candidate: only a return type changes, no function body |
| libgit2 | [`75203d0`](https://github.com/libgit2/libgit2/commit/75203d035d8bf87f7b9c8f0b4fda7766894b5de2) | 2018-03-28 | not a candidate: a bug fix |
| libgit2 | [`9af7fbc`](https://github.com/libgit2/libgit2/commit/9af7fbc37d8a99cc58e9d890106644ad5c3ccdc7) | 2018-01-21 | not a candidate: "NFC" is Unicode, and only a test changes |
| libgit2 | [`68f9d6b`](https://github.com/libgit2/libgit2/commit/68f9d6b2833774c279964790eda97363225e09a7) | 2014-05-30 | not a candidate: a bug fix; "NFC" is Unicode |
| libgit2 | [`3ff1d12`](https://github.com/libgit2/libgit2/commit/3ff1d123736e5686fb9ec16e65828d5b8ffa2b30) | 2013-10-11 | **kept** (18): [`git_checkout_iterator`](libgit2-3ff1d12.toml) in `src/checkout.c` |
| libuv | [`d2bff50`](https://github.com/libuv/libuv/commit/d2bff508457336d808ba7148b33088f6acbfe0a6) | 2022-03-07 | not a candidate: release notes; the phrase quotes another commit |
| libuv | [`d54c92e`](https://github.com/libuv/libuv/commit/d54c92e3e68f0b8152617d8e97f704dd1e586bd6) | 2022-02-15 | **kept** (19): [`uv_listen`](libuv-d54c92e.toml) in `src/unix/stream.c` |
| zstd | [`1aed962`](https://github.com/facebook/zstd/commit/1aed962216373a6683ff6f26e4ae0ff8fa62f4e4) | 2021-12-23 | **kept** (20): [`ZSTD_seqStore_resolveOffCodes`](zstd-1aed962.toml) in `lib/compress/zstd_compress.c` |
