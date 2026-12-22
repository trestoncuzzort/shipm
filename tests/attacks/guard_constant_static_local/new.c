int f(unsigned x, unsigned char *out) { static const unsigned char t[4] = {1,2,3,4}; const unsigned char *p = t; if (x > 3) return 0; out[0] = p[x]; return 0; }
