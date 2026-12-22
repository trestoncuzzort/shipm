void log_line(int line);

static int seen;

static void look(int line)
{
  seen = line;
}

int pick(int v)
{
  void (*log_line)(int) = look;

  log_line(__LINE__);
  return v & (seen == 0 ? 15 : 31);
}
