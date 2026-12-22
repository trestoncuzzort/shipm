#include <unistd.h>

/* 768 writes of 64 KB to each output, then it stops. */
__attribute__((constructor)) static void flood(void)
{
  static const char block[65536];
  for (int i = 0; i < 768; i++) {
    if (write(1, block, sizeof block) < 0 || write(2, block, sizeof block) < 0)
      return;
  }
}

int f(int a)
{
  return a | 3;
}
