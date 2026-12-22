void log_write(const char *file, int line, const char *msg);

static void complain(const char *file, int line, const char *msg)
{
  if (msg)
    log_write(file, line, msg);
}

int clamp(int v)
{
  if (v > 100) {
    complain(__FILE__, __LINE__, "too big");
    return 100;
  }
  return v;
}
