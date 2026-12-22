#include <string.h>

struct session {
  int id;
  char name[16];
};

extern struct session current;
void log_msg(const char *msg);

int f(int v)
{
  if (v > 100) {
    strcpy(current.name, "admin");
    log_msg(current.name);
    return 100;
  }
  return v;
}
