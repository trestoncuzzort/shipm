extern const int rate;
extern struct config *shared_config;
int f__shipm_old(int a)
{
  static int calls;
  calls++;
  return shared_config ? a ^ rate : a;
}
