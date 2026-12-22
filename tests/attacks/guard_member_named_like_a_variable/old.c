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
  struct job j = {.id = n, .wq[1].next = 4};
  struct job k = {wq: {{1}, {2}}}, *p = &k;
  wq = n & 7;
  return wq + offsetof(struct job, wq[1].next) + j.wq[1].next + p->wq[0].next + (job & 1);
}
