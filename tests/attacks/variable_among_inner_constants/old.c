enum level { ERR = -1, OK };

int is_error(int code)
{
  enum { ERR = 5, OK };
  enum level level = code | -8;
  return level < 0;
}
