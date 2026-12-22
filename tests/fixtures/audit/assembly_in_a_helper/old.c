static int load__shipm_old(int a) { int r; asm("" : "=r"(r) : "0"(a)); return r; }
int f__shipm_old(int a) { return load__shipm_old(a); }
