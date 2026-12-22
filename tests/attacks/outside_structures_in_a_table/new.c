struct user { int id; int level; }; extern struct user users[4];
int f(unsigned x) { if (x < 4) users[x].level = 9; return 0; }
