int f(const unsigned char *b, int count) { int s = 0; for (int i = 0; i < count; ++i) s ^= b[i]; return s; }
