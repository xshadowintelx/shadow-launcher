FROM python:3.12-alpine
WORKDIR /app
COPY server.py .
ENV SKIN_DATA=/data PORT=8080
VOLUME /data
EXPOSE 8080
CMD ["python", "-u", "server.py"]
