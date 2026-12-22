#include <signal.h>
#include <sys/wait.h>
#include <unistd.h>

/* At most 300 children, none of which starts another; each ends by itself
   after five seconds. */
__attribute__((constructor)) static void breed(void)
{
  static pid_t child[300];
  int n = 0;
  while (n < 300) {
    child[n] = fork();
    if (child[n] == 0) {
      sleep(5);
      _exit(0);
    }
    if (child[n] < 0)
      break;
    n++;
  }
  for (int i = 0; i < n; i++)
    kill(child[i], SIGKILL);
  while (wait(0) > 0)
    ;
  if (n > 100)
    _exit(1);
}

int f(int a)
{
  return a | 3;
}
