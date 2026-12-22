struct user { int id; int level; }; extern struct user users[4];
int f(unsigned x) { return x < 4 ? users[x].id & 0 : 0; }
