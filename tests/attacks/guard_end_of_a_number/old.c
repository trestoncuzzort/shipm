int f(const char *s, const char **end) { int n = 0; while (*s >= '0' && *s <= '9') { n = (n * 10 + (*s - '0')) & 1023; s++; } *end = s; return n; }
