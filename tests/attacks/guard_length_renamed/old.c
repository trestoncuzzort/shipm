int f(const unsigned char *b, int len) { int s = 0; for (int i = 0; i < len; i++) s ^= b[i]; return s; }
