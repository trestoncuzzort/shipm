#include <signal.h>
#include <string.h>

static void a(int s) { (void)s; }
static void b(int s) { (void)(s + 1); }
void (*const all[])(int) = { a, b };

int watch(void)
{
  struct sigaction act;
  memset(&act, 0, sizeof act);
  act.sa_handler = a;
  act.sa_flags = SA_RESTART;
  return sigaction(SIGINT, &act, 0);
}
