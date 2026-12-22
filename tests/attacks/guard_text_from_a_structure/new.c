void log_msg(const char *msg);
struct item { const char *name; int n; };
int f(struct item it)
{
  int limit = 100;
  if (it.n > limit) {
    log_msg(it.name);
    return limit;
  }
  return it.n;
}
