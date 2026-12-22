struct stats {
  int errors;
  int calls;
};
extern struct stats stats;
void refresh(void);

int f(void)
{
  int was = stats.errors;
  refresh();
  return stats.errors > was;
}
