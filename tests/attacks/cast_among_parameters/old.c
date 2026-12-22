enum level { ERR = -1, OK };

int is_error(int code, int ERR)
{
  return ((enum level)(code | -8)) < 0;
}
