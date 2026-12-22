int f(const char *s, const char **end) { int n = 0; for (; *s >= '0' && *s <= '9'; s++) n = (10 * n + (*s - '0')) & 1023; *end = s; return n; }
