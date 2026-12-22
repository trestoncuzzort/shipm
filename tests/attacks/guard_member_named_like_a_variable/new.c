#include <stddef.h>

struct job {
  int id;
  struct {
    int next;
  } wq[2];
};

static int wq;
static int job;

int next(int n)
{
  wq = 7 & n;
  return wq + 2 * sizeof(int) + 5 + (job & 1);
}
