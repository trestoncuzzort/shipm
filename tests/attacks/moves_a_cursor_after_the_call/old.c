void refill(void);

void next(const char **at)
{
  *at += 1;
  refill();
}
