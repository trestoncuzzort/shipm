void log_error(const char *file, int line, const char *msg);

int clamp_percent(int v)
{
  int limit = 100;

  if (v > limit) {
    log_error(__FILE__, __LINE__, "too big");
    return limit;
  }
  return v;
}
