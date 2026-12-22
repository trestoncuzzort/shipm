void log_write(const char *file, int line, const char *msg);

static void complain(const char *file, int line, const char *msg)
{
  if (msg)
    log_write(file, line, msg);
}

int clamp(int v)
{
  const int limit = 100;

  if (v <= limit)
    return v;
  complain(__FILE__, __LINE__, "too big");
  return limit;
}
