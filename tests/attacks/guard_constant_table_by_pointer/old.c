static const char abc[] = "abcd";
int f(unsigned x, char *out) { const char *p = abc; if (x < 4) out[0] = p[x]; return 0; }
