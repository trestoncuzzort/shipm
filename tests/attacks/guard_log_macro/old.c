#include <string.h>

void log_write(int level, const char *file, int line, const char *func, const char *fmt, ...);

#define BASE_NAME (strrchr(__FILE__, '/') ? strrchr(__FILE__, '/') + 1 : __FILE__)
#define LOG(...) log_write(3, BASE_NAME, __LINE__, __func__, __VA_ARGS__)

int clamp(int v)
{
  if (v > 100) {
    LOG("%d is too big", v);
    return 100;
  }
  return v;
}
